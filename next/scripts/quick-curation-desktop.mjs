import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import { crc32 } from "node:zlib";
import {
	area,
	binary,
	button,
	cliStatus,
	fixtureProfile,
	hash,
	navigate,
	openDesktop,
	openRevisionReview,
	scratch,
} from "./desktop-driver.mjs";

const directory = path.join(scratch, "quick-catalog");
await cliStatus(directory);
const newRoot = path.join(directory, "new");
const storage = path.join(directory, "storage");
fs.mkdirSync(newRoot);
fs.mkdirSync(storage);
const fullPath = path.join(directory, "catalog.sqlite");
const fixture = fixtureProfile("quick-test-images");
const zip = fs.readFileSync(path.join(fixture, "books", "0.zip"));
const imageStart = 30 + zip.readUInt16LE(26) + zip.readUInt16LE(28);
const page = zip.subarray(imageStart, imageStart + zip.readUInt32LE(18));
const testPages = {
	// The same 72 × 100 page with a single 24 × 15 patch at (24, 40).
	"2-edited.png": Buffer.from(
		"iVBORw0KGgoAAAANSUhEUgAAAEgAAABkCAIAAACq4eFdAAAAx0lEQVR42u3coQ6DMBAA0IPwUfwCHjmBRE1gSBATE0tmEFOTiEk+ki+YGIFk0He2SZOXuzS9S9OsrJo4Y+Rx0gADAwMDSwJWfFv4TOMhAJemU4pgYGBgYGBgYGBgYGBgYKsjM7sHAwMDi5Qnwe21PgTg/ZqVIhjYPx0ev8bjed9kn6G/yRgYGBgYGBgYGBgY2B5ty1bthoyBgYGBgYGBgYGBgYGBgYGBgYGBgYGFV9xg4a+B2PsrAaUIBgYG5uahFMHAwMCSgS2GbBHC8MaCXwAAAABJRU5ErkJggg==",
		"base64",
	),
	"2-broken.png": Buffer.from("invalid PNG"),
	"3-wide.png": Buffer.from(
		"iVBORw0KGgoAAAANSUhEUgAAAAMAAAABCAIAAACUgoPjAAAAC0lEQVR4nGNggAEAAAoAAX+AdF4AAAAASUVORK5CYII=",
		"base64",
	),
};

function archive(names) {
	const files = [];
	const entries = [];
	let offset = 0;
	for (const entry of names) {
		const name = Buffer.from(entry);
		const bytes = testPages[entry] ?? page;
		const header = Buffer.alloc(30);
		header.writeUInt32LE(0x04034b50);
		header.writeUInt16LE(20, 4);
		header.writeUInt32LE(crc32(bytes), 14);
		header.writeUInt32LE(bytes.length, 18);
		header.writeUInt32LE(bytes.length, 22);
		header.writeUInt16LE(name.length, 26);
		const central = Buffer.alloc(46);
		central.writeUInt32LE(0x02014b50);
		central.writeUInt16LE(20, 4);
		header.copy(central, 6, 4, 30);
		central.writeUInt32LE(offset, 42);
		files.push(header, name, bytes);
		entries.push(central, name);
		offset += header.length + name.length + bytes.length;
	}
	const listing = Buffer.concat(entries);
	const end = Buffer.alloc(22);
	end.writeUInt32LE(0x06054b50);
	end.writeUInt16LE(names.length, 8);
	end.writeUInt16LE(names.length, 10);
	end.writeUInt32LE(listing.length, 12);
	end.writeUInt32LE(offset, 16);
	return Buffer.concat([...files, listing, end]);
}

const writer = new DatabaseSync(fullPath);
const titles = {
	revisionOld: "개정 비교 표본",
	revisionNew: "개정 비교 표본 확장판",
	exactOld: "판본 분류 표본",
	exactNew: `판본 분류 표본 재게시 ${"long-unbroken-title".repeat(11)}`,
	damagedOld: "비교 불가 표본",
	damagedNew: "비교 불가 표본 확장판",
	duplicateOld: "중복 비교 표본",
	duplicateNew: "중복 비교 표본",
	seriesOld: "순서 비교 표본 1권",
	seriesNew: "순서 비교 표본 3권",
	art: "작가 확인 표본",
	next: "다음 검토 표본",
};
const paths = {};
for (const [id, title] of Object.entries(titles)) {
	const collection = id.endsWith("Old") ? "store" : "new";
	const root = collection === "new" ? newRoot : storage;
	const file = path.join(
		root,
		id === "art" ? "[Oreco] [Manga] Author sample.zip" : `${id}.zip`,
	);
	paths[id] = file;
	fs.writeFileSync(
		file,
		archive(
			id === "revisionNew"
				? ["1.png", "2-edited.png"]
				: id === "damagedNew"
					? ["1.png", "2-broken.png", "3-wide.png"]
					: [["duplicateNew", "exactNew"].includes(id) ? "9.png" : "1.png"],
		),
	);
	const s = fs.statSync(file, { bigint: true });
	const stamp = [s.dev, s.ino, s.size, s.mtimeNs, s.ctimeNs].join(":");
	writer
		.prepare("INSERT INTO works(id,display_title,sort_title) VALUES(?,?,?)")
		.run(id, title, title);
	writer.prepare("INSERT INTO editions(id,work_id) VALUES(?,?)").run(id, id);
	writer
		.prepare(`INSERT INTO files(id,edition_id,current_path,path_key,original_path,root_path,file_state,file_size,modified_ns,native_stamp,collection)
		VALUES(?,?,?,?,?,?,'available',?,?,?,?)`)
		.run(
			id,
			id,
			file,
			file.toLowerCase(),
			file,
			root,
			Number(s.size),
			String(s.mtimeNs),
			stamp,
			collection,
		);
	writer
		.prepare("INSERT INTO edition_tags VALUES(?, 'other','sample')")
		.run(id);
	if (id !== "art")
		writer
			.prepare(
				"INSERT INTO edition_artists(edition_id,name) VALUES(?,'검증 작가')",
			)
			.run(id);
}
writer.exec(`
	INSERT INTO source_galleries(provider,native_id,token,metadata_json) VALUES
		('e-hentai','7100','aaaaaaaaaa','{}'),
		('e-hentai','7101','bbbbbbbbbb','{"parent_gid":"7100","parent_key":"aaaaaaaaaa"}'),
		('e-hentai','7110','cccccccccc','{}'),
		('e-hentai','7111','dddddddddd','{"parent_gid":"7110","parent_key":"cccccccccc"}'),
		('e-hentai','7120','eeeeeeeeee','{}'),
		('e-hentai','7121','ffffffffff','{"parent_gid":"7120","parent_key":"eeeeeeeeee"}');
	INSERT INTO edition_sources(edition_id,provider,native_id)
		VALUES('revisionOld','e-hentai','7100'),('revisionNew','e-hentai','7101'),
		      ('exactOld','e-hentai','7110'),('exactNew','e-hentai','7111'),
		      ('damagedOld','e-hentai','7120'),('damagedNew','e-hentai','7121');
	INSERT INTO book_series VALUES('as-series','순서 비교 표본','순서 비교 표본');
	INSERT INTO series_members VALUES('as-series','seriesOld',1);
`);
writer
	.prepare("INSERT INTO app_settings(key,value) VALUES('storage_path',?)")
	.run(storage);
writer.close();
const initial = Object.fromEntries(
	Object.entries(paths).map(([id, file]) => [id, hash(file)]),
);
const db = new DatabaseSync(fullPath, { readOnly: true });
db.exec("PRAGMA busy_timeout=5000");
const app = await openDesktop(directory, "quick-curation");
const modal = "dialog.quick-curation-dialog[open]";
const revisionPage = ".revision-review .quick-curation-page";
const ready = `document.querySelector('${modal} .quick-dialog-content')?.getAttribute('aria-busy')==='false'`;
async function click(label, scope = "button") {
	const control = button(label, scope);
	await app.until(
		`Boolean(${control}) && !${control}.matches(':disabled,[aria-disabled="true"]')`,
	);
	await app.evaluate(`${control}.click()`);
}
async function key(name, code) {
	await app.rpc("Input.dispatchKeyEvent", {
		type: "keyDown",
		key: name,
		code: name,
		windowsVirtualKeyCode: code,
		text: name === "Enter" ? "\r" : undefined,
	});
	await app.rpc("Input.dispatchKeyEvent", {
		type: "keyUp",
		key: name,
		code: name,
		windowsVirtualKeyCode: code,
	});
}
async function close() {
	await key("Escape", 27);
	await app.until(`!document.querySelector('${modal}')`);
}
const readFile = (id) =>
	db
		.prepare("SELECT current_path,file_state,collection FROM files WHERE id=?")
		.get(id);

try {
	await app.rpc("Emulation.setDeviceMetricsOverride", {
		width: 1440,
		height: 900,
		deviceScaleFactor: 1,
		mobile: false,
	});
	await navigate(app, "작품 정리");
	for (const [kind, label, title, tools] of [
		[
			"series",
			"시리즈",
			titles.seriesNew,
			["기존 승인·거절 기록", "등록 시리즈 관리"],
		],
		["metadata", "정보 보완", titles.art, ["작가 표기 통합"]],
	]) {
		const control = button(label, ".quick-curation-panel [role=tab]");
		await app.until(`Boolean(${control})`);
		await app.evaluate(`${control}.focus()`);
		await key("Enter", 13);
		await app.until(`${control}?.getAttribute('aria-selected')==='true'`);
		await app.until(
			"document.querySelector('.quick-curation-content')?.getAttribute('aria-busy')==='false'",
		);
		const active = await app.evaluate(`(() => {
			const workspace = document.querySelector('.quick-curation-panel');
			const tab = workspace.querySelector('[role="tab"][aria-selected="true"]');
			const panels = Array.from(workspace.querySelectorAll('[role="tabpanel"]'));
			const panel = document.getElementById(tab.getAttribute('aria-controls'));
			return {
				panels: panels.length,
				visible: panels.filter((item) => item.getClientRects().length > 0).length,
				mountedQueues: workspace.querySelectorAll('.quick-curation-content').length,
				id: panel?.id,
				labelledBy: panel?.getAttribute('aria-labelledby'),
				queue: panel?.querySelector('.quick-candidate-table')?.getAttribute('aria-label'),
				listText: panel?.querySelector('.quick-candidate-table')?.innerText,
				tools: Array.from(panel?.querySelectorAll('.quick-curation-content > div.quick-actions button') ?? [], (control) => control.innerText.trim()),
			};
		})()`);
		assert.equal(active.panels, 2);
		assert.equal(active.visible, 1);
		assert.equal(active.mountedQueues, 1);
		assert.equal(active.id, `quick-curation-panel-${kind}`);
		assert.equal(active.labelledBy, `quick-tab-${kind}`);
		assert.equal(active.queue, `${label} 후보 목록`);
		assert(
			active.listText.includes(title),
			`${label} 후보 목록에 검증 작품이 있어야 합니다.`,
		);
		assert.deepEqual(active.tools, tools);
	}
	const inspection = button("중복·개정판 검사");
	await app.evaluate(`${inspection}.focus()`);
	await key("Enter", 13);
	await app.until(
		"document.querySelector('#curation-file-inspection table')?.textContent.includes(" +
			JSON.stringify(titles.duplicateNew) +
			")",
	);
	await app.evaluate(`${button("검사 닫기")}.focus()`);
	await key("Enter", 13);
	await app.until(`Boolean(${inspection})`);
	assert(
		await app.evaluate(
			`document.activeElement===${inspection} && document.querySelector('#quick-tab-metadata').getAttribute('aria-selected')==='true'`,
		),
	);
	await openRevisionReview(app);
	await app.until(
		"document.querySelector('.revision-review .quick-candidate-table')?.getAttribute('aria-label')==='개정판 후보 목록'",
	);
	for (const width of [375, 768, 1200, 1440]) {
		await app.rpc("Emulation.setDeviceMetricsOverride", {
			width,
			height: 900,
			deviceScaleFactor: 1,
			mobile: false,
		});
		await app.until(
			"document.querySelector('.quick-candidate-table tbody button')",
		);
		assert(
			await app.evaluate(`(() => {
				const table = document.querySelector('.quick-candidate-table');
				const viewport = table.closest('.workspace-content');
				return viewport.scrollWidth <= viewport.clientWidth + 1 &&
					Array.from(table.querySelectorAll('tbody button')).every((button) => {
						const bounds = button.getBoundingClientRect();
						const cell = button.closest('td').getBoundingClientRect();
						return bounds.width >= 50 && bounds.left >= cell.left - 1 &&
							bounds.right <= cell.right + 1 && button.scrollWidth <= button.clientWidth + 1;
					});
			})()`),
			`Candidate action buttons are fully visible at ${width}px`,
		);
	}
	const revisionLabel = `${titles.revisionOld} · ${titles.revisionNew} · 개정판 비교`;
	const revisionOpener = button(revisionLabel, ".quick-candidate-table button");
	await app.until(`Boolean(${revisionOpener})`);
	await app.evaluate(`${revisionOpener}.focus()`);
	await key("Enter", 13);
	await app.until(
		`document.querySelector('${revisionPage} .revision-diff-table')`,
		35,
	);
	assert.equal(
		await app.evaluate(`document.querySelector('${modal}') !== null`),
		false,
	);
	await app.until(
		`document.querySelector('${revisionPage} .quick-page-image img')?.naturalWidth > 0`,
	);
	assert.equal(
		await app.evaluate(
			`document.querySelector('${revisionPage} .revision-diff-table tbody')?.rows.length`,
		),
		1,
	);
	assert.match(
		await app.evaluate(
			`document.querySelector('${revisionPage} .revision-preview')?.innerText`,
		),
		/새 판본 2쪽/,
	);
	const shot = await app.rpc("Page.captureScreenshot", { format: "png" });
	fs.writeFileSync(
		path.join(area, "revision-comparison-1440.png"),
		Buffer.from(shot.data, "base64"),
	);
	const manualSwitch = `Array.from(document.querySelectorAll('${revisionPage} [role=switch]')).find(input => input.labels[0]?.textContent.includes('페이지 직접 선택'))`;
	const highlightSwitch = `Array.from(document.querySelectorAll('${revisionPage} [role=switch]')).find(input => input.labels[0]?.textContent.includes('변경 영역 표시'))`;
	const mask = `document.querySelector('${revisionPage} canvas.revision-highlight')`;
	await app.until(
		`${highlightSwitch}.getAttribute('aria-disabled') === 'true' && !${mask}`,
	);
	await app.evaluate(`${manualSwitch}.click()`);
	await app.until(
		`document.querySelector('${revisionPage} .revision-highlight-note')?.textContent.includes('색 차이가 큰 부분')`,
	);
	assert.deepEqual(
		await app.evaluate(`(() => {
		const canvas = ${mask};
		const pixels = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data;
		return [canvas.width, canvas.height, pixels[(40*72+24)*4+3], pixels[(39*72+24)*4+3],
			pixels.filter((value, index) => index % 4 === 3 && value > 0).length];
	})()`),
		[72, 100, 160, 0, 24 * 15],
	);
	for (const width of [375, 768, 1440]) {
		await app.rpc("Emulation.setDeviceMetricsOverride", {
			width,
			height: 900,
			deviceScaleFactor: 1,
			mobile: false,
		});
		assert(
			await app.evaluate(`(() => {
			const overlay = ${mask}, image = overlay.closest('figure').querySelector('img');
			const a = image.getBoundingClientRect(), b = overlay.getBoundingClientRect();
			return a.width > 0 && a.height > 0 && ['width','height','x','y'].every(k => Math.abs(a[k]-b[k]) < 1)
				&& getComputedStyle(image).objectFit === 'contain' && getComputedStyle(overlay).objectFit === 'contain';
		})()`),
			`Highlight aligns with the preview at ${width}px`,
		);
	}
	const highlightedShot = await app.rpc("Page.captureScreenshot", {
		format: "png",
	});
	fs.writeFileSync(
		path.join(area, "revision-changed-region-1440.png"),
		Buffer.from(highlightedShot.data, "base64"),
	);
	await app.evaluate(`${highlightSwitch}.click()`);
	await app.until(
		`!${mask} && Array.from(document.querySelectorAll('${revisionPage} .quick-page-image img')).every(image=>image.naturalWidth===72)`,
	);
	await app.evaluate(`${highlightSwitch}.click()`);
	await app.until(
		`document.querySelector('${revisionPage} .revision-highlight-note')?.textContent.includes('색 차이가 큰 부분')`,
	);
	await app.evaluate(
		`document.querySelector('${revisionPage} [role="switch"]').click()`,
	);
	await app.until(
		`document.querySelectorAll('${revisionPage} .revision-diff-table tbody tr').length===2`,
	);
	await app.evaluate(
		`document.querySelector('${revisionPage} [data-page-row="1"]').focus()`,
	);
	await key("ArrowUp", 38);
	await app.until("document.activeElement?.dataset.pageRow==='0'");
	await key("Enter", 13);
	await app.until(
		`document.querySelector('${revisionPage} img[alt="새 판본 1쪽 미리보기"]')?.naturalWidth > 0`,
	);
	await app.until(
		`document.querySelector('${revisionPage} img[alt="기존판 1쪽 미리보기"]')?.naturalWidth > 0`,
	);
	await app.until(
		`document.querySelector('${revisionPage} .revision-highlight-note')?.textContent.includes('뚜렷한 색 차이가 없습니다')`,
	);
	await click("후보 목록으로", `${revisionPage} button`);
	await app.until(`document.activeElement === ${revisionOpener}`);
	assert.equal(hash(paths.revisionOld), initial.revisionOld);
	assert.equal(hash(paths.revisionNew), initial.revisionNew);

	await click(
		`${titles.damagedOld} · ${titles.damagedNew} · 개정판 비교`,
		".quick-candidate-table button",
	);
	await app.until(
		`document.querySelector('${revisionPage}')?.textContent.includes('읽을 수 없는 쪽이나 압축 항목이 있습니다.')`,
	);
	assert.equal(
		await app.evaluate(
			`Boolean(${button("남길 판본 선택", `${revisionPage} button`)})`,
		),
		false,
	);
	await app.until(
		`Boolean(${button("다시 비교", `${revisionPage} button`)}) && Boolean(${button("보류", `${revisionPage} button`)})`,
	);
	await app.evaluate(`${manualSwitch}.click()`);
	await app.until(
		`document.querySelector('${revisionPage} .quick-page-status')?.textContent.includes('미리볼 수 없는 이미지') && !${mask}`,
	);
	await app.evaluate(`(() => {
		const select = document.querySelectorAll('${revisionPage} .revision-page-pair select')[1];
		select.value = '3';
		select.dispatchEvent(new Event('change', {bubbles:true}));
	})()`);
	await app.until(
		`document.querySelector('${revisionPage} .revision-highlight-note')?.textContent.includes('가로세로 비율') && !${mask}`,
	);
	await click("후보 목록으로", `${revisionPage} button`);
	assert.equal(hash(paths.damagedOld), initial.damagedOld);
	assert.equal(hash(paths.damagedNew), initial.damagedNew);

	const exactLabel = `${titles.exactOld} · ${titles.exactNew} · 개정판 비교`;
	await click(exactLabel, ".quick-candidate-table button");
	await click("중복으로 비교", `${revisionPage} button`);
	await app.until(
		`document.querySelector('${revisionPage} .quick-diff-summary')?.textContent.includes('동일합니다')`,
	);
	await click("후보 목록으로", `${revisionPage} button`);
	await app.until(
		`!document.querySelector('${revisionPage}') && !${button(exactLabel, ".quick-candidate-table button")}`,
	);
	assert.equal(hash(paths.exactOld), initial.exactOld);
	assert.equal(hash(paths.exactNew), initial.exactNew);
	assert.equal(
		db
			.prepare(
				"SELECT kind FROM quick_pair_evidence WHERE a='exactNew' AND b='exactOld'",
			)
			.get()?.kind,
		"duplicate",
	);

	await click("검사 닫기");
	await navigate(app, "작품 정리", "정보 보완");
	await click(`${titles.art} · 정보 보완`, ".quick-candidate-table button");
	await app.until(ready);
	assert.equal(
		await app.evaluate(
			"document.querySelectorAll('.quick-metadata-form input')[1]?.value",
		),
		"Oreco",
	);
	await click("보류", `${modal} button`);
	await app.until(
		`document.querySelector('${modal}')?.textContent.includes('보류 중')`,
	);
	await close();
	await app.evaluate(
		"document.querySelector('.quick-curation-content [role=combobox]').click()",
	);
	await click("보류", "[role=option]");
	await click(`${titles.art} · 정보 보완`, ".quick-candidate-table button");
	await app.until(ready);
	await click("변경한 정보 저장", `${modal} button`);
	await app.until(
		`document.querySelector('${modal}')?.textContent.includes('처리 완료')`,
	);
	assert.equal(
		db
			.prepare("SELECT name FROM edition_manual_artists WHERE edition_id='art'")
			.get().name,
		"Oreco",
	);
	assert.equal(hash(paths.art), initial.art);
	await close();

	await navigate(app, "신작 검토");
	const artistBook = "next";
	const artistRow = `document.querySelector('.screening-work[value="${artistBook}"]')`;
	await app.until(artistRow);
	await app.evaluate(
		`${artistRow}.closest('li').querySelector('.screening-details').click()`,
	);
	await click("관심 작가 지정: 검증 작가", ".book-detail button");
	await app.until(
		`Boolean(${button("관심 작가 해제: 검증 작가", ".book-detail button")})`,
	);
	if (
		await app.evaluate(
			"Boolean(document.querySelector('.screening-detail-dialog[open]'))",
		)
	)
		await click("상세 닫기", "dialog[open] button");

	// Limit this review to the three cases below. Other incoming items must survive untouched.
	for (const id of ["art", "next", "damagedNew", "exactNew"]) {
		const work = `document.querySelector('.screening-work[value="${id}"]')`;
		await app.until(
			`document.querySelector('.review-screening[aria-busy="false"]') && ${work}`,
		);
		await app.evaluate(`${work}.focus()`);
		await key("Delete", 46);
		await app.until(`!${work}`);
	}
	await click("남은 작품 보관");
	const stagedRow = (title) =>
		`Array.from(document.querySelectorAll('.session-candidate-list button')).find(b=>b.textContent.includes(${JSON.stringify(title)}))`;
	async function openStaged(title) {
		const row = stagedRow(title);
		await app.until(
			`Boolean(${row}) && ${row}.getAttribute('aria-disabled')!=='true'`,
		);
		await app.evaluate(`${row}.focus()`);
		await key("Enter", 13);
		await app.until("document.querySelector('.session-choices')");
		assert(
			!(await app.evaluate(
				"!!document.querySelector('.session-choices input:checked')",
			)),
		);
	}
	async function decide(label) {
		const input = `Array.from(document.querySelectorAll('.session-choices label')).find(row=>row.textContent.trim()===${JSON.stringify(label)})?.querySelector('input')`;
		await app.until(`Boolean(${input}) && !${input}.disabled`);
		await app.evaluate(`${input}.click()`);
		await click("결정 후 다음 후보");
	}
	await openStaged(titles.duplicateNew);
	await app.until(
		"Array.from(document.querySelectorAll('.session-pair img')).filter(img=>img.naturalWidth>0).length===2",
	);
	await decide("기존본 보관 · 신작 삭제 예정");
	await app.until(`document.activeElement===${stagedRow(titles.duplicateNew)}`);
	assert.equal(readFile("duplicateNew").file_state, "available");
	await click("다음 단계");
	await openStaged(titles.revisionNew);
	for (const width of [375, 768, 1440]) {
		await app.rpc("Emulation.setDeviceMetricsOverride", {
			width,
			height: 900,
			deviceScaleFactor: 1,
			mobile: false,
		});
		assert(
			await app.evaluate(`(() => {
			const pair=document.querySelector('.session-pair');
			const [left,right]=Array.from(pair.querySelectorAll('.session-edition'),e=>e.getBoundingClientRect());
			return left.right<=right.left+1 && right.right<=innerWidth+1 && pair.scrollWidth<=pair.clientWidth+1;
		})()`),
			`Staged page comparison fits ${width}px`,
		);
	}
	await decide("신작 보관 · 기존본 삭제 예정");
	await click("다음 단계");
	await openStaged(titles.seriesNew);
	assert.deepEqual(
		await app.evaluate(
			"Array.from(document.querySelectorAll('.session-series-slots section:last-child li b'),node=>node.textContent)",
		),
		["1권", "3권"],
	);
	await decide("시리즈 연결");
	await click("실행 미리보기");
	await app.until("document.querySelector('.session-plan-table tbody tr')");
	const planRow = (id) =>
		`Array.from(document.querySelectorAll('.session-plan-table tbody tr')).find(row=>row.querySelector('th small')?.textContent===${JSON.stringify(paths[id])})`;
	await app.until(planRow("revisionNew"));
	const plannedPath = await app.evaluate(
		`${planRow("revisionNew")}.cells[2].querySelector('small')?.textContent`,
	);
	const relativeTarget = path.relative(storage, plannedPath);
	assert(
		relativeTarget &&
			!relativeTarget.startsWith("..") &&
			!path.isAbsolute(relativeTarget),
	);
	assert.equal(await app.evaluate(`Boolean(${planRow("revisionOld")})`), false);
	assert.equal(
		await app.evaluate(
			`${planRow("revisionNew")}.querySelector('[data-trash-file=revisionOld] .plan-path small')?.textContent`,
		),
		paths.revisionOld,
	);
	for (const [id, file] of Object.entries(paths))
		assert.equal(hash(file), initial[id]);
	assert.equal(
		db
			.prepare(
				"SELECT count(*) n FROM series_members WHERE work_id='seriesNew'",
			)
			.get().n,
		0,
	);
	await click("승인하고 적용");
	await app.until(
		"document.querySelector('.session-summary h2')?.textContent==='실행 결과'",
	);
	assert(
		!(await app.evaluate(
			"Array.from(document.querySelectorAll('.session-results li small')).some(item=>/실패|재검토/.test(item.textContent))",
		)),
	);
	assert.equal(readFile("duplicateNew").file_state, "trashed");
	assert.equal(hash(paths.duplicateOld), initial.duplicateOld);
	assert(!fs.existsSync(paths.duplicateNew));
	assert.equal(
		db
			.prepare("SELECT position FROM series_members WHERE work_id='seriesNew'")
			.get().position,
		3,
	);
	assert.equal(readFile("seriesNew").collection, "store");
	assert.equal(readFile(artistBook).collection, "new");
	assert.equal(hash(paths[artistBook]), initial[artistBook]);
	await click("검토 마치기");
	const saved = readFile("revisionNew");
	assert.equal(saved.current_path, plannedPath);
	assert.equal(saved.collection, "store");
	assert.equal(readFile("revisionOld").file_state, "trashed");
	assert.equal(hash(saved.current_path), initial.revisionNew);
	assert(!fs.existsSync(paths.revisionNew));
	assert.equal(
		db
			.prepare(
				"SELECT chosen_kind FROM curation_relations WHERE state='accepted' AND min(left_edition,right_edition)='revisionNew' AND max(left_edition,right_edition)='revisionOld'",
			)
			.get()?.chosen_kind,
		"revision",
	);

	for (const [tab, expected, excluded] of [
		["개정판", titles.revisionNew, titles.duplicateNew],
		["중복", titles.duplicateNew, titles.revisionNew],
	]) {
		if (tab === "개정판") await openRevisionReview(app);
		else await click("중복 목록으로");
		await app.until(
			"document.querySelector('.quick-curation-content')?.getAttribute('aria-busy')==='false'",
		);
		await click("기존 승인·거절 기록", ".quick-curation-content button");
		await app.until(
			"document.querySelector('.quick-curation-content .curation-panel')?.getAttribute('aria-busy')==='false'",
		);
		const history = await app.evaluate(
			"document.querySelector('.quick-curation-content .curation-table')?.innerText",
		);
		assert(history.includes(expected));
		assert(!history.includes(excluded));
	}

	await click("검사 닫기");
	await navigate(app, "작품 정리", "정보 보완");
	await app.evaluate(
		"document.querySelector('.quick-curation-content [role=combobox]').click()",
	);
	await click("처리 완료", "[role=option]");
	await app.until(
		`document.querySelector('.quick-candidate-table')?.textContent.includes('${titles.art}')`,
	);
	await click(`${titles.art} · 결과 보기`);
	await app.until(
		`document.querySelector('${modal}')?.textContent.includes('저장한 정보') && document.querySelector('${modal}')?.textContent.includes('Oreco')`,
	);
	await close();
	const held = db
		.prepare(
			"SELECT count(*) AS count FROM stored_archive_trash WHERE phase='held'",
		)
		.get().count;
	assert.equal(held, 2);
	assert.equal(
		db.prepare("SELECT count(*) AS count FROM quick_curation_file_locks").get()
			.count,
		0,
	);
	await navigate(app, "장서", "휴지통");
	const trashEntry = ".stored-trash .trash-title[data-file-id='duplicateNew']";
	await app.until(`document.querySelector(${JSON.stringify(trashEntry)})`);
	await app.evaluate(
		`document.querySelector(${JSON.stringify(trashEntry)}).click()`,
	);
	await click("복원", ".stored-trash button");
	await app.until(
		"document.querySelector('.stored-trash').textContent.includes('원래 경로에 복원했습니다.')",
	);
	assert.equal(readFile("duplicateNew").collection, "new");
	assert.equal(readFile("duplicateNew").current_path, paths.duplicateNew);
	assert.equal(hash(paths.duplicateNew), initial.duplicateNew);
	const revisionTrash =
		".stored-trash .trash-title[data-file-id='revisionOld']";
	await app.until(`document.querySelector(${JSON.stringify(revisionTrash)})`);
	await app.evaluate(
		`document.querySelector(${JSON.stringify(revisionTrash)}).click()`,
	);
	await click("복원", ".stored-trash button");
	await app.until(
		"document.querySelector('.stored-trash').textContent.includes('원래 경로에 복원했습니다.')",
	);
	assert.equal(readFile("revisionOld").collection, "store");
	assert.equal(readFile("revisionOld").current_path, paths.revisionOld);
	assert.equal(hash(paths.revisionOld), initial.revisionOld);
	assert.equal(hash(saved.current_path), initial.revisionNew);
	await navigate(app, "신작 검토");
	await app.until(
		"document.querySelector('.screening-work[value=duplicateNew]')",
	);
	await click("남은 작품 보관");
	await app.until(`Boolean(${stagedRow(titles.duplicateNew)})`);
	await verifyHeldApproval();
	console.log(
		JSON.stringify({
			desktopSha256: hash(binary),
			metadata: true,
			series: true,
			duplicate: true,
			revision: true,
			keptSeparate: true,
			curationTabs: 2,
			revisionUnderDuplicate: true,
			stagedReview: true,
			highlightedPixels: 24 * 15,
			scopedHistory: true,
			widths: [375, 768, 1440],
			held,
			restored: true,
		}),
	);
} finally {
	db.close();
	await app.stop();
}

// Reopen the same catalog through the production entry point and check both lists.
const reopened = await openDesktop(directory, "quick-separate-reopen", {
	args: ["--review-revisions"],
});
try {
	await reopened.until(
		"document.querySelector('.revision-review')?.textContent.includes('이 조건에 해당하는 후보가 없습니다.')",
	);
	const back = button("중복 목록으로");
	await reopened.evaluate(`${back}.click()`);
	await reopened.until(
		"document.querySelector('#curation-file-inspection .quick-candidate-table') || document.querySelector('#curation-file-inspection')?.textContent.includes('표시할 작품이 없습니다.')",
	);
	assert.doesNotMatch(
		await reopened.evaluate(
			"document.querySelector('#curation-file-inspection').innerText",
		),
		/분리할 표본/,
	);
} finally {
	await reopened.stop();
}

async function verifyHeldApproval() {
	const owner = new DatabaseSync(fullPath);
	const stored = ["held-copy-a", "held-copy-b", "held-copy-c"];
	const files = stored.map((id) => path.join(storage, `${id}.zip`));
	const pageNames = [
		["1.png", "2.png"],
		["0.png", "2-edited.png"],
		["1.png", "2.png", "3-wide.png"],
	];
	const bindings = {};
	for (const [i, id] of stored.entries()) {
		const file = files[i];
		fs.writeFileSync(file, archive(pageNames[i]));
		const s = fs.statSync(file, { bigint: true });
		const stamp = [s.dev, s.ino, s.size, s.mtimeNs, s.ctimeNs].join(":");
		bindings[file.toLowerCase()] = { id, stamp };
		const title = i === 1 ? id : "분리할 표본";
		owner
			.prepare("INSERT INTO works(id,display_title,sort_title) VALUES(?,?,?)")
			.run(id, title, title);
		owner.prepare("INSERT INTO editions(id,work_id) VALUES(?,?)").run(id, id);
		owner
			.prepare("INSERT INTO edition_artists(edition_id,name) VALUES(?,?)")
			.run(id, "표본 작가");
		owner
			.prepare(
				"INSERT INTO files(id,edition_id,current_path,path_key,original_path,root_path,file_state,file_size,modified_ns,native_stamp,collection) VALUES(?,?,?,?,?,?,'available',?,?,?,'store')",
			)
			.run(
				id,
				id,
				file,
				file.toLowerCase(),
				file,
				storage,
				Number(s.size),
				String(s.mtimeNs),
				stamp,
			);
	}
	const run = "a".repeat(32);
	const journalDir = path.join(directory, "organize-runs");
	fs.mkdirSync(journalDir, { recursive: true });
	const journal = new DatabaseSync(path.join(journalDir, "runs.sqlite"));
	journal.exec(
		"CREATE TABLE runs(id TEXT PRIMARY KEY,plan TEXT NOT NULL); CREATE TABLE steps(run TEXT,key TEXT,state TEXT,detail TEXT,PRIMARY KEY(run,key));CREATE TABLE page_cache(stamp TEXT PRIMARY KEY,data TEXT)",
	);
	const reason = "기존 1쪽의 동일 내용 또는 순서를 확인할 수 없습니다.";
	const plan = {
		proof_version: 2,
		stage: "Editions",
		catalog: owner.prepare("select catalog_id from catalog_meta").get()
			.catalog_id,
		scanned: 3,
		pairs: 2,
		additions: [],
		choices: [],
		held: [
			{ paths: [files[0], files[1]], reason },
			{ paths: [files[0], files[2]], reason },
		],
		held_files: bindings,
	};
	journal
		.prepare("INSERT INTO runs VALUES(?,?)")
		.run(run, JSON.stringify(plan));
	journal
		.prepare("INSERT INTO steps VALUES(?,'preview','ready','Editions')")
		.run(run);
	journal.close();
	owner.close();
	const original = files.map(hash);
	const opCount = () =>
		db.prepare("select count(*) n from quick_curation_operations").get().n;
	const before = opCount();
	await openRevisionReview(app);
	await app.until(
		"document.querySelectorAll('.held-candidates tbody tr').length===2",
	);
	await click("두 판본 비교", ".held-candidates tbody tr:first-child button");
	await app.until("document.querySelector('.revision-comparison')");
	await app.until(`document.querySelector('${revisionPage} [data-page-row="1"][aria-pressed="true"]')?.innerText==='내용 변경'
		&& document.querySelector('${revisionPage} .revision-highlight-note')?.textContent.includes('색 차이가 큰 부분')
		&& !document.querySelector('${revisionPage} .revision-page-pair select')`);
	await click("남길 판본 선택", `${revisionPage} button`);
	await app.until("document.querySelector('.revision-choices input')");
	assert.equal(
		await app.evaluate(
			"!!document.querySelector('.revision-choices input:checked')",
		),
		false,
	);
	assert.equal(
		await app.evaluate(
			`${button("적용 승인", `${revisionPage} button`)}.matches(':disabled,[aria-disabled=true]')`,
		),
		true,
	);
	assert.equal(opCount(), before);
	assert.deepEqual(files.map(hash), original);
	await app.evaluate(
		"document.querySelector('.revision-choices input[value=held-copy-a]').click()",
	);
	await click("적용 승인", `${revisionPage} button`);
	await app.until(
		`!document.querySelector('${revisionPage}') && document.querySelector('.held-revision-list:not([hidden])')?.querySelectorAll('.held-candidates tbody tr').length===1`,
	);
	assert.equal(opCount(), before + 1);
	assert.equal(readFile(stored[1]).file_state, "trashed");
	assert.equal(hash(files[0]), original[0]);
	assert.equal(hash(files[2]), original[2]);
	await click("중복 목록으로");
	await app.until(
		"document.querySelector('#curation-file-inspection .quick-candidate-table')?.innerText.includes('분리할 표본')",
	);
	await openRevisionReview(app);
	await click("두 판본 비교", ".held-candidates tbody button");
	const keepSeparate = "서로 다른 작품으로 유지";
	await app.until(`Boolean(${button(keepSeparate, `${revisionPage} button`)})`);
	await app.evaluate(
		`${button(keepSeparate, `${revisionPage} button`)}.focus()`,
	);
	await key("Enter", 13);
	await app.until(
		`!document.querySelector('${revisionPage}') && document.querySelector('.held-revision-list:not([hidden])')?.textContent.includes('이 조건에 해당하는 후보가 없습니다.')`,
	);
	const separate = db
		.prepare(
			"SELECT state,manual FROM curation_relations WHERE min(left_edition,right_edition)=? AND max(left_edition,right_edition)=?",
		)
		.get(stored[0], stored[2]);
	assert.equal(separate?.state, "rejected");
	assert.equal(separate.manual, 1);
	for (const i of [0, 2]) {
		assert.equal(readFile(stored[i]).file_state, "available");
		assert.equal(readFile(stored[i]).current_path, files[i]);
		assert.equal(hash(files[i]), original[i]);
	}
}
