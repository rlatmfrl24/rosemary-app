import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import { crc32 } from "node:zlib";
import {
	area,
	button,
	chooseOption,
	cliStatus,
	fixtureProfile,
	hash,
	navigate,
	openDesktop,
	scratch,
} from "./desktop-driver.mjs";

// The shared fixture has one stored PNG. Copy its ZIP records with distinct page names.
function archiveWithPages(single, count) {
	const originalEnd = single.subarray(-22);
	const centralAt = originalEnd.readUInt32LE(16);
	const locals = [];
	const directories = [];
	let offset = 0;
	for (let i = 1; i <= count; i++) {
		const local = Buffer.from(single.subarray(0, centralAt));
		const directory = Buffer.from(single.subarray(centralAt, -22));
		const name = "page" + String(i).padStart(3, "0") + ".png";
		assert.equal(local.readUInt16LE(26), name.length);
		local.write(name, 30);
		directory.write(name, 46);
		directory.writeUInt32LE(offset, 42);
		locals.push(local);
		directories.push(directory);
		offset += local.length;
	}
	const central = Buffer.concat(directories);
	const end = Buffer.from(originalEnd);
	end.writeUInt16LE(count, 8);
	end.writeUInt16LE(count, 10);
	end.writeUInt32LE(central.length, 12);
	end.writeUInt32LE(offset, 16);
	return Buffer.concat([...locals, central, end]);
}

const directory = path.join(scratch, "staged-review");
await cliStatus(directory);
const incoming = path.join(directory, "new");
const storage = path.join(directory, "storage");
fs.mkdirSync(incoming);
fs.mkdirSync(storage);
const single = fs.readFileSync(
	path.join(fixtureProfile("staged-sample"), "books", "0.zip"),
);
const two = archiveWithPages(single, 2);
const three = archiveWithPages(single, 3);
// Valid ZIP container and matching archive hashes, but an undecodable PNG page.
const broken = Buffer.from(single);
const payloadOffset = 30 + broken.readUInt16LE(26) + broken.readUInt16LE(28);
broken[payloadOffset] ^= 0xff;
const centralOffset = broken.readUInt32LE(broken.length - 6);
const crc = crc32(broken.subarray(payloadOffset, centralOffset));
broken.writeUInt32LE(crc, 14);
broken.writeUInt32LE(crc, centralOffset + 16);
const sources = [
	["new-copy", "신작 중복 표본", "new", two, true],
	["old-copy", "기존 중복 표본", "store", two, true],
	["new-broken", "깨진 압축 사본", "new", broken, true],
	["old-broken", "읽을 수 없는 원판", "store", broken, true],
	["new-bonus", "다음 비교 표본", "new", three, true],
	["old-bonus", "낱장 묶음", "store", three, true],
	["new-edition", "개정된 원고", "new", two, false],
	["old-edition", "이전 원고", "store", single, false],
	["new-reissue", "후속 판본 표본", "new", two, false],
	["old-reissue", "첫 판본 표본", "store", single, false],
	["series-old", "푸른 분수 1권", "store", single, false],
	["series-new", "푸른 분수 2권", "new", single, false],
	["purge-me", "영구삭제 검증 작품", "new", single, false],
];
const db = new DatabaseSync(path.join(directory, "catalog.sqlite"));
db.exec("PRAGMA busy_timeout=5000");
const paths = new Map();
for (const [id, title, collection, bytes, duplicate] of sources) {
	const root = collection === "new" ? incoming : storage;
	const file = path.join(root, id + ".zip");
	fs.writeFileSync(file, bytes);
	paths.set(id, file);
	const stat = fs.statSync(file, { bigint: true });
	const stamp = [
		stat.dev,
		stat.ino,
		stat.size,
		stat.mtimeNs,
		stat.ctimeNs,
	].join(":");
	db.prepare(
		"INSERT INTO works(id,display_title,sort_title) VALUES(?,?,?)",
	).run(id, title, title);
	db.prepare("INSERT INTO editions(id,work_id) VALUES(?,?)").run(id, id);
	db.prepare(
		"INSERT INTO files(id,edition_id,current_path,path_key,original_path,root_path,file_state,file_size,modified_ns,native_stamp,collection,sha256) VALUES(?,?,?,?,?,?,'available',?,?,?,?,?)",
	).run(
		id,
		id,
		file,
		file.toLowerCase(),
		file,
		root,
		Number(stat.size),
		String(stat.mtimeNs),
		stamp,
		collection,
		duplicate ? createHash("sha256").update(bytes).digest("hex") : null,
	);
	db.prepare(
		"INSERT INTO edition_artists(edition_id,name) VALUES(?,'검증 작가')",
	).run(id);
}
db.exec(`
	INSERT INTO edition_tags(edition_id,namespace,value) VALUES
		('new-copy','theme','도시 풍경'),('new-copy','theme','수채화'),('new-copy','theme','여행'),('new-copy','theme','풍경'),('purge-me','theme','원고');
	INSERT INTO quick_pair_evidence(a,b,a_stamp,b_stamp,kind)
		SELECT a.id,b.id,a.native_stamp,b.native_stamp,'duplicate'
		FROM files a,files b WHERE a.id='new-edition' AND b.id='old-edition';
	INSERT INTO source_galleries(provider,native_id,token,metadata_json) VALUES
		('e-hentai','8100','aaaaaaaaaa','{}'),('e-hentai','8101','bbbbbbbbbb','{"parent_gid":"8100","parent_key":"aaaaaaaaaa"}');
	INSERT INTO edition_sources(edition_id,provider,native_id) VALUES('old-reissue','e-hentai','8100'),('new-reissue','e-hentai','8101');
	INSERT INTO book_series VALUES('fountain','푸른 분수','푸른 분수');
	INSERT INTO series_members VALUES('fountain','series-old',1);
`);
db.prepare("INSERT INTO app_settings(key,value) VALUES('storage_path',?)").run(
	storage,
);
const initialHashes = new Map(
	Array.from(paths, ([id, file]) => [id, hash(file)]),
);
const domain = () =>
	Object.fromEntries(
		["files", "file_reviews", "curation_relations", "series_members"].map(
			(table) => [
				table,
				db.prepare("SELECT * FROM " + table + " ORDER BY rowid").all(),
			],
		),
	);
let app;
const row = ".session-candidate-list button";
const options = ".session-choices input";
const stageActions = ".review-stage-actions button";
const valid = (expression) =>
	`Boolean(${expression}) && !${expression}.matches(':disabled,[aria-disabled=true]')`;
async function clickControl(expression) {
	await app.until(valid(expression));
	await app.evaluate(expression + ".click()");
}
const click = (label, scope = "button") => clickControl(button(label, scope));
async function select(label) {
	const target = `Array.from(document.querySelectorAll('.session-choices label')).find(e=>e.textContent.trim()===${JSON.stringify(label)})?.querySelector('input')`;
	await clickControl(target);
}
async function captureScreen(name) {
	const rail = "document.querySelector('ol[aria-label=\"검수 단계\"]')";
	assert.equal(await app.evaluate(rail + "?.children.length"), 5);
	assert.equal(
		await app.evaluate(
			rail + "?.querySelectorAll('button,a,[role=button]').length",
		),
		0,
	);
	for (const width of [375, 768, 1440]) {
		await app.rpc("Emulation.setDeviceMetricsOverride", {
			width,
			height: width === 375 ? 812 : 900,
			deviceScaleFactor: 1,
			mobile: false,
		});
		await app.until(
			`innerWidth===${width} && !document.fonts.status.includes("loading")`,
		);
		await app.evaluate(
			"document.querySelectorAll('.review-session, .review-screening, .session-detail-scroll').forEach(region => region.scrollTo(0,0))",
		);
		assert(
			await app.evaluate("document.documentElement.scrollWidth <= innerWidth"),
			`${name} overflows at ${width}px`,
		);
		assert(
			await app.evaluate(`(() => {
				const footers = document.querySelectorAll('.review-stage-footer');
				if (footers.length !== 1) return false;
				const buttons = Array.from(footers[0].querySelectorAll('.review-stage-actions button'));
				return buttons.length > 0 && buttons.every(button => {
					const rect = button.getBoundingClientRect();
					return rect.width > 0 && rect.left >= 0 && rect.right <= innerWidth && rect.top >= 0 && rect.bottom <= innerHeight;
				});
			})()`),
			`${name} keeps the stage actions together and visible at ${width}px`,
		);
		if (name === "screening") {
			assert(
				await app.evaluate(`(() => {
				const cards=Array.from(document.querySelectorAll('.screening-card'));
				const clear=(a,b)=>a.right<=b.left+1 || b.right<=a.left+1 || a.bottom<=b.top+1 || b.bottom<=a.top+1;
				return cards.length===7 && cards.every((card,i)=>{
					const box=card.getBoundingClientRect(), title=card.querySelector('.screening-work strong').getBoundingClientRect();
					const cover=card.querySelector('.screening-cover').getBoundingClientRect(), actions=card.querySelector('.screening-card-actions').getBoundingClientRect();
					return clear(title,cover) && clear(cover,actions) && clear(title,actions)
						&& actions.right<=box.right+1 && (i===0 || box.top>=cards[i-1].getBoundingClientRect().bottom-1);
				});
			})()`),
				`Screening rows and their controls fit at ${width}px`,
			);
		}
		if (name === "duplicate-detail" || name === "revision-detail") {
			assert(
				await app.evaluate(
					"Array.from(document.querySelectorAll('.session-edition img')).every(image => { const box=image.closest('.quick-page-image').getBoundingClientRect(), fit=image.getBoundingClientRect(); return getComputedStyle(image).objectFit==='contain' && fit.width>0 && fit.height>0 && fit.left>=box.left-1 && fit.top>=box.top-1 && fit.right<=box.right+1 && fit.bottom<=box.bottom+1; })",
				),
				"Both complete pages fit inside their comparison panes",
			);
		}
		if (name === "summary")
			assert(
				await app.evaluate(
					"document.querySelector('.session-plan-table caption').getBoundingClientRect().height<60",
				),
				"Preview caption remains a horizontal line",
			);
		const backgrounds = [];
		for (const scheme of ["light", "dark"]) {
			await app.rpc("Emulation.setEmulatedMedia", {
				features: [{ name: "prefers-color-scheme", value: scheme }],
			});
			await app.until(
				`matchMedia('(prefers-color-scheme: ${scheme})').matches`,
			);
			backgrounds.push(
				await app.evaluate(
					"getComputedStyle(document.querySelector('.workspace-header')).backgroundColor",
				),
			);
			if (name === "summary")
				assert(
					await app.evaluate(
						"document.querySelector('.session-plan-scroll').scrollWidth <= document.querySelector('.session-plan-scroll').clientWidth+1",
					),
					`Preview columns fit ${width}px`,
				);
			const shot = await app.rpc("Page.captureScreenshot", { format: "png" });
			fs.writeFileSync(
				path.join(area, `staged-${name}-${width}-${scheme}.png`),
				Buffer.from(shot.data, "base64"),
			);
		}
		assert.notEqual(
			backgrounds[0],
			backgrounds[1],
			"Native theme follows the operating system color scheme",
		);
	}
}
async function press(key, code, modifiers = 0) {
	for (const type of ["keyDown", "keyUp"]) {
		await app.rpc("Input.dispatchKeyEvent", {
			type,
			key,
			code: key,
			windowsVirtualKeyCode: code,
			modifiers,
			text: type === "keyDown" && key === "Enter" ? "\r" : undefined,
		});
	}
}
async function reopen(label, expectedScreen) {
	if (app) await app.stop();
	app = await openDesktop(directory, label);
	if (expectedScreen) {
		await app.until(
			"document.querySelector('.workspace-header h1')?.textContent==='신작 검토'",
		);
		await app.until(expectedScreen);
	} else await navigate(app, "신작 검토");
}
try {
	await reopen("staged-screening");
	const screeningReady =
		"document.querySelector('.review-screening[aria-busy=false]')";
	const work = "document.querySelector('.screening-work[value=new-copy]')";
	const purgeRow = "document.querySelector('.screening-work[value=purge-me]')";
	const pane = "document.querySelector('#screening-inspector')";
	await app.rpc("Emulation.setDeviceMetricsOverride", {
		width: 1440,
		height: 900,
		deviceScaleFactor: 1,
		mobile: false,
	});
	await app.until(`${screeningReady} && ${work}`);
	await clickControl(work);
	await app.until(
		`${pane}?.querySelector('h2')?.textContent==='신작 중복 표본' && ${pane}.getBoundingClientRect().left>${work}.getBoundingClientRect().right`,
	);
	assert.equal(
		await app.evaluate("Boolean(document.querySelector('dialog[open]'))"),
		false,
	);
	assert.equal(
		await app.evaluate(
			"document.querySelectorAll('.review-screening input[type=checkbox]:not([role=switch])').length",
		),
		0,
	);
	const cardTag =
		work +
		".closest('li').querySelector('button[aria-label=\"theme:도시 풍경\"]')";
	const detailTag =
		pane + ".querySelector('button[aria-label=\"theme:도시 풍경\"]')";
	for (const [trigger, label, value] of [
		[cardTag, "선호", "preferred"],
		[detailTag, "비선호", "excluded"],
		[cardTag, "미선택", "neutral"],
	]) {
		await clickControl(trigger);
		const radio = `Array.from(document.querySelectorAll('[role=menuitemradio]')).find(b=>b.textContent.trim()===${JSON.stringify(label)})`;
		await clickControl(radio);
		await app.until(
			`${screeningReady} && ${cardTag}?.dataset.preference===${JSON.stringify(value)} && ${detailTag}?.dataset.preference===${JSON.stringify(value)}`,
		);
		const settings = JSON.parse(
			db.prepare("SELECT value FROM app_settings WHERE key='intake'").get()
				.value,
		);
		assert.equal(
			settings.preferred.includes("theme:도시 풍경"),
			value === "preferred",
		);
		assert.equal(
			settings.excluded.includes("theme:도시 풍경"),
			value === "excluded",
		);
	}
	await click("관심 작가 지정: 검증 작가", "#screening-inspector button");
	await click("작가 보관", "#screening-inspector button");
	await app.until(
		`${work}.closest('li').textContent.includes('작가 보관 예정')`,
	);
	await app.rpc("Emulation.setDeviceMetricsOverride", {
		width: 768,
		height: 900,
		deviceScaleFactor: 1,
		mobile: false,
	});

	await app.until("innerWidth===768");
	const narrowPoint = await app.evaluate(`(() => {
		const work = ${work};
		work.scrollIntoView({block: "center"});
		const box = work.getBoundingClientRect();
		return {x: box.left + 12, y: box.top + 12};
	})()`);
	await app.evaluate(`(() => {
		const original = window.fetch;
		window.stopRecordingViewer = () => { window.fetch = original };
		window.fetch = (input, options) => {
			if (new URL(input, location.href).pathname !== "/library_open_file") return original(input, options);
			const {fileId} = JSON.parse(options.body);
			window.requestedViewerFile = fileId;
			return Promise.resolve(new Response(JSON.stringify({fileId, processId: 1}), {
				headers: {"Content-Type": "application/json", "Tauri-Response": "ok"},
			}));
		};
	})()`);
	async function clickNarrowCard(clickCount) {
		for (const type of ["mousePressed", "mouseReleased"]) {
			await app.rpc("Input.dispatchMouseEvent", {
				type,
				...narrowPoint,
				button: "left",
				clickCount,
			});
		}
	}
	await clickNarrowCard(1);
	await clickNarrowCard(2);
	await app.until(
		`window.requestedViewerFile === "new-copy" && !document.querySelector(".screening-detail-dialog[open]")`,
	);
	await app.evaluate("window.stopRecordingViewer()");
	await clickNarrowCard(1);
	const narrowDelete = button(
		"파일 영구삭제",
		".screening-detail-dialog[open] button",
	);
	await app.until(`Boolean(${narrowDelete})`);
	await app.evaluate(`${narrowDelete}.focus()`);
	await press("Delete", 46, 8);
	await app.until(
		`document.querySelector(".archive-delete-dialog[open]")?.textContent.includes(${JSON.stringify(paths.get("new-copy"))})`,
	);
	await press("Escape", 27);
	await app.until(
		"!document.querySelector('.archive-delete-dialog[open]') && document.querySelector('.screening-detail-dialog[open]')",
	);
	assert.equal(hash(paths.get("new-copy")), initialHashes.get("new-copy"));
	await click("상세 닫기", ".screening-detail-dialog button");
	await app.until(`document.activeElement===${work}`);
	await app.rpc("Emulation.setDeviceMetricsOverride", {
		width: 1440,
		height: 900,
		deviceScaleFactor: 1,
		mobile: false,
	});
	await app.until(`${pane}?.querySelector("h2")`);
	await app.evaluate(`${work}.focus()`);
	await press("ArrowDown", 40);
	await app.until(
		`${pane}?.querySelector('h2')?.textContent===document.activeElement?.getAttribute('aria-label') && document.activeElement!==${work}`,
	);
	await clickControl(work);
	await captureScreen("screening");
	await clickControl(purgeRow);
	const purge = button("파일 영구삭제", "#screening-inspector button");
	await clickControl(purge);
	const dialog = "document.querySelector('.archive-delete-dialog[open]')";
	await app.until(
		`${dialog}?.textContent.includes(${JSON.stringify(paths.get("purge-me"))}) && document.activeElement===${button("취소", ".archive-delete-dialog button")}`,
	);
	await captureScreen("delete-confirm");
	await click("취소", ".archive-delete-dialog button");
	await app.until(`!${dialog}`);
	assert.equal(hash(paths.get("purge-me")), initialHashes.get("purge-me"));
	await click("남은 작품 보관");
	await app.until("document.querySelector('.session-candidate-list button')");
	// Selecting the current navigation item also starts at full screening.
	await navigate(app, "신작 검토");
	await app.until(`${screeningReady} && ${purgeRow}`);
	await clickControl(purgeRow);
	await app.until(
		`${pane}?.querySelector('h2')?.textContent==='영구삭제 검증 작품'`,
	);
	await app.evaluate(`${purge}.focus()`);
	await press("Delete", 46, 8);
	await app.until(
		`${dialog}?.textContent.includes(${JSON.stringify(paths.get("purge-me"))}) && document.activeElement===${button("영구삭제", ".archive-delete-dialog button")}`,
	);
	assert(fs.existsSync(paths.get("purge-me")));
	await press("Enter", 13);
	await app.until(`!${dialog} && !${purgeRow}`);
	assert(!fs.existsSync(paths.get("purge-me")));
	assert.equal(
		db.prepare("SELECT file_state FROM files WHERE id='purge-me'").get()
			.file_state,
		"deleted",
	);
	const afterPurge = JSON.parse(
		db
			.prepare("SELECT draft_json FROM review_sessions WHERE status='draft'")
			.get().draft_json,
	).session;
	assert.equal(afterPurge.scope.length, 6);
	assert(!afterPurge.scope.some((b) => b.fileId === "purge-me"));
	await reopen("staged-screening-restored", screeningReady);
	await app.until("document.querySelectorAll('.screening-work').length===6");
	const before = domain();
	await click("이어서 검토");
	await app.until("document.querySelector('.session-candidate-list button')");
	await captureScreen("duplicates-list");
	for (const [next, heading] of [
		["다음 단계", "개정판 후보"],
		["다음 단계", "시리즈 연결"],
		["실행 미리보기", "최종 미리보기"],
	]) {
		await click(next);
		await app.until(
			`document.querySelector('.session-heading h2')?.textContent===${JSON.stringify(heading)}`,
		);
	}
	await app.until("document.querySelector('.session-plan-table tbody tr')");
	assert.equal(
		await app.evaluate(
			"document.querySelectorAll('.session-plan-table .plan-action[data-kind=trash],.session-plan-table .plan-action[data-kind=series]').length",
		),
		0,
	);
	assert.deepEqual(domain(), before);
	for (const heading of ["시리즈 연결", "개정판 후보", "중복 후보"]) {
		await click("이전 단계");
		await app.until(
			`document.querySelector('.session-heading h2')?.textContent===${JSON.stringify(heading)}`,
		);
	}
	await clickControl(
		`Array.from(document.querySelectorAll('${row}')).find(button=>button.textContent.includes('신작 중복 표본'))`,
	);
	await app.until("document.querySelectorAll('.session-pair img').length===2");
	await select("중복 아님");
	await click("다음 단계", stageActions);
	await app.until(
		"document.querySelector('.session-heading h2')?.textContent==='개정판 후보'",
	);
	await clickControl(`document.querySelector('${row}')`);
	await app.until("document.querySelector('.session-choices')");
	await click("이전 단계", stageActions);
	await app.until(
		"document.querySelector('.session-heading h2')?.textContent==='중복 후보'",
	);
	await openPair("new-copy.zip");
	assert.equal(
		await app.evaluate(
			`document.querySelectorAll('${options}:checked').length`,
		),
		0,
		"Step navigation does not save a radio choice",
	);
	await click("이전 단계", stageActions);
	await app.until(
		`${screeningReady} && document.activeElement?.textContent==='신작 전체 검수'`,
	);
	await click("이어서 검토", stageActions);
	await app.until("document.querySelector('.session-candidate-list button')");
	await openPair("new-copy.zip");
	await app.until("document.querySelectorAll('.session-pair img').length===2");
	assert.equal(
		await app.evaluate(
			`document.querySelectorAll('${options}:checked').length`,
		),
		0,
	);
	await app.until(
		"document.querySelector('.comparison-verdict')?.textContent.includes('일치')",
	);
	assert(
		await app.evaluate(
			"document.querySelector('.session-page-tools input').disabled",
		),
	);
	const enlarge =
		"document.querySelector('.session-edition .page-zoom-trigger')";
	await clickControl(enlarge);
	await app.until(
		"document.querySelector('.review-page-zoom[open] img')?.naturalWidth>0",
	);
	await press("Escape", 27);
	await app.until(
		"!document.querySelector('.review-page-zoom[open]') && document.querySelector('.session-pair') && document.activeElement===" +
			enlarge,
	);
	await captureScreen("duplicate-detail");
	// A verified ZIP can still fail to display in the webview. Retry the same panel before allowing a destructive draft.
	await app.evaluate(
		"document.querySelector('.session-edition img').dispatchEvent(new Event('error'))",
	);
	await app.until(
		"Array.from(document.querySelectorAll('.session-notice')).some(note=>note.textContent.includes('1쪽 미리보기 실패'))",
	);
	assert.equal(
		await app.evaluate(
			"Array.from(document.querySelectorAll('.session-choices label')).filter(label=>label.textContent.includes('삭제 예정') && label.querySelector('input').disabled).length",
		),
		2,
	);
	await click("미리보기 다시 시도", ".session-edition:first-child button");
	await app.until(
		"document.querySelector('.session-edition:first-child img')?.naturalWidth>0 && Array.from(document.querySelectorAll('.session-choices label')).filter(label=>label.textContent.includes('삭제 예정') && !label.querySelector('input').disabled).length===2",
	);
	await click("다음 페이지 쌍");
	await app.until(
		"document.querySelector('.session-edition header span')?.textContent.includes('2 / 2쪽')",
	);
	await reopen("staged-detail-restored", screeningReady);
	await click("이어서 검토");
	await app.until("document.querySelector('.session-detail')");
	await app.until(
		"document.querySelector('.session-edition header span')?.textContent.includes('2 / 2쪽')",
	);
	await click("후보 목록");
	await app.until(
		`document.activeElement?.matches('${row}') && /미확인|미선택/.test(document.activeElement.textContent)`,
	);
	await clickControl(
		`Array.from(document.querySelectorAll('${row}')).find(button=>button.textContent.includes('신작 중복 표본'))`,
	);
	await select("기존본 보관 · 신작 삭제 예정");
	await click("결정 후 다음 후보");
	// Saving an explicit decision opens another candidate without choosing for the user.
	await app.until(
		"document.querySelector('.session-detail') && !document.querySelector('.session-pair')?.textContent.includes('new-copy.zip') && document.querySelector('.session-choices')",
	);
	assert.equal(
		await app.evaluate(
			`document.querySelectorAll('${options}:checked').length`,
		),
		0,
	);
	await click("다음 단계", stageActions);
	await app.until(
		"document.querySelector('.session-heading h2')?.textContent==='개정판 후보'",
	);
	await click("이전 단계", stageActions);
	await app.until(
		"Array.from(document.querySelectorAll('.session-decision[data-decided=true]')).some(item=>item.textContent.includes('기존 중복 표본 보관'))",
	);
	async function openPair(name) {
		await clickControl(
			`Array.from(document.querySelectorAll('${row}')).find(button=>button.textContent.includes(${JSON.stringify(name)}))`,
		);
		await app.until("document.querySelector('.session-choices')");
	}
	async function backIfDetail() {
		await app.until(
			"!document.querySelector('.review-session button[aria-disabled=true][value]') && (document.querySelector('.session-choices') || document.querySelector('.session-candidate-list button'))",
		);
		if (await app.evaluate("!!document.querySelector('.session-choices')"))
			await click("후보 목록");
	}
	for (const [name, choice] of [
		["new-bonus.zip", "중복 아님"],
		["new-edition.zip", "개정판으로 검토"],
	]) {
		await openPair(name);
		await select(choice);
		await click("결정 후 다음 후보");
		await app.until(
			`!Array.from(document.querySelectorAll('.session-pair h3')).some(heading=>heading.innerText===${JSON.stringify(name)})`,
		);
		await backIfDetail();
	}
	await openPair("new-broken.zip");
	assert.equal(
		await app.evaluate(
			"Array.from(document.querySelectorAll('.session-choices label')).filter(label=>label.textContent.includes('삭제 예정') && label.querySelector('input').disabled).length",
		),
		2,
	);
	await app.until(`Boolean(${button("다시 비교")})`);
	await click("선택 없이 다음 후보");
	await app.until(
		`document.activeElement?.matches('${row}') && /미확인|미선택/.test(document.activeElement.textContent)`,
	);
	await click("다음 단계");
	await app.until(
		"document.querySelector('.session-heading h2')?.textContent.includes('개정판 후보')",
	);
	await captureScreen("revisions-list");
	await openPair("new-edition.zip");
	await clickControl("document.querySelector('.session-page-tools input')");
	await app.until(
		"document.querySelector('.session-page-tools input')?.checked && document.querySelector('.session-page-tools .session-actions')?.textContent.includes('1 / 1쌍')",
	);
	await app.until(
		"document.querySelector('.comparison-verdict')?.textContent.includes('신작에만') && document.querySelector('.session-page-change')?.textContent.includes('신작에만')",
	);
	await captureScreen("revision-detail");
	await select("두 판본 별도 보관");
	await click("결정 후 다음 후보");
	await app.until(
		"document.querySelector('.session-pair')?.textContent.includes('new-reissue.zip')",
	);
	await click("선택 없이 다음 후보");
	await click("다음 단계");
	await app.until(
		"document.querySelector('.session-heading h2')?.textContent.includes('시리즈 연결')",
	);
	await captureScreen("series-list");
	await clickControl(`document.querySelector('${row}')`);
	await app.until("document.querySelector('.session-series')");
	await captureScreen("series-detail");
	await select("시리즈 연결");
	await click("결정 후 다음 후보");
	await click("실행 미리보기");
	await app.until("document.querySelector('.session-plan-table tbody tr')");
	assert.deepEqual(domain(), before);
	for (const [id, file] of paths)
		if (id !== "purge-me") assert.equal(hash(file), initialHashes.get(id));
	async function assertGroupedConsequence(keeper, loser) {
		const keptRow = `document.querySelector('tr[data-file="${keeper}"]')`;
		const consequence = `${keptRow}?.querySelector('[data-trash-file="${loser}"]')`;
		await app.until(`Boolean(${consequence})`);
		assert.equal(
			await app.evaluate(
				`Boolean(document.querySelector('tr[data-file="${loser}"]'))`,
			),
			false,
		);
		const loserTitle = sources.find(([id]) => id === loser)[1];
		assert(
			(
				await app.evaluate(`${consequence}.querySelector('summary').innerText`)
			).includes(loserTitle),
		);
		await clickControl(`${consequence}.querySelector('summary')`);
		await app.until(`${consequence}.open`);
		const evidence = await app.evaluate(
			`Array.from(${consequence}.querySelectorAll('.plan-path small'),p=>p.textContent)`,
		);
		assert.equal(evidence[0], paths.get(loser));
		assert(
			evidence[1] && path.isAbsolute(evidence[1]),
			"The grouped trash consequence has its own destination",
		);
		await clickControl(`${consequence}.querySelector('summary')`);
	}
	await assertGroupedConsequence("old-copy", "new-copy");
	const search = "document.querySelector('.plan-filters input')";
	const previewRows =
		"document.querySelectorAll('.session-plan-table tbody tr[data-file]')";
	const totalRows = await app.evaluate(previewRows + ".length");
	await chooseOption(app, "#plan-kind", "휴지통 이동 (1)");
	await app.until(
		previewRows +
			".length===1 && document.querySelector('tr[data-file=old-copy]')",
	);
	await app.evaluate(search + ".focus()");
	await app.rpc("Input.insertText", { text: "new-copy.zip" });
	await app.until(
		search + ".value==='new-copy.zip' && " + previewRows + ".length===1",
	);
	await app.rpc("Input.insertText", { text: "찾을수없음" });
	await app.until(
		"document.querySelector('.plan-empty') && " + previewRows + ".length===0",
	);
	await click("필터 초기화");
	await app.until(previewRows + ".length===" + totalRows);
	assert(
		await app.evaluate(
			"document.querySelector('tr[data-file=series-new]').textContent.includes('푸른 분수 2권')",
		),
	);
	await captureScreen("summary");
	const draft = db.prepare(
		"SELECT id, version, draft_json FROM review_sessions WHERE status='draft'",
	);
	const savedDraft = draft.get();
	const beforeScreening = domain();
	await reopen("staged-preview-before-full-screening", screeningReady);
	assert(
		!(await app.evaluate(
			"Boolean(document.querySelector('.session-summary'))",
		)),
	);
	await app.until(`${screeningReady} && ${work}`);
	const point = await app.evaluate(`(() => {
		const row = ${work};
		row.scrollIntoView({block: 'center'});
		const rect = row.getBoundingClientRect();
		return {x: rect.left + 10, y: rect.top + 10};
	})()`);
	for (const type of ["mousePressed", "mouseReleased"]) {
		await app.rpc("Input.dispatchMouseEvent", {
			type,
			...point,
			button: "left",
			clickCount: 1,
		});
	}
	await app.until(`document.activeElement===${work}`);
	await press("Delete", 46, 8);
	await app.until(
		`${dialog}?.textContent.includes(${JSON.stringify(paths.get("new-copy"))})`,
	);
	await press("Escape", 27);
	await app.until(`!${dialog} && document.activeElement===${work}`);
	await press("Delete", 46);
	await app.until(
		`!${work} && document.querySelector('.review-totals')?.textContent.includes('숨김 1편')`,
	);
	assert.equal(
		await app.evaluate(
			"Boolean(document.querySelector('.archive-delete-dialog[open]'))",
		),
		false,
	);
	assert.deepEqual(draft.get(), savedDraft);
	await captureScreen("screening-draft-hidden");
	await click("다시 불러오기", ".screening-controls button");
	await app.until(`${screeningReady} && ${work}`);
	assert.deepEqual(domain(), beforeScreening);
	await click("이어서 검토");
	await app.until("document.querySelector('.session-plan-table tbody tr')");
	assert.deepEqual(draft.get(), savedDraft);
	await assertGroupedConsequence("old-copy", "new-copy");
	await click("이전 단계");
	await app.until(
		"document.querySelector('.session-heading h2')?.textContent==='시리즈 연결'",
	);
	await click("실행 미리보기");
	const undecided =
		"document.querySelector('.session-plan-table tr[data-file=new-broken] button')";
	await clickControl(undecided);
	await app.until("document.querySelector('.session-choices')");
	assert.equal(
		await app.evaluate(
			`document.querySelectorAll('${options}:checked').length`,
		),
		0,
	);
	await select("중복 아님");
	await click("결정 후 미리보기", ".candidate-decision-actions button");
	await clickControl(undecided);
	await click("선택 지우기");
	await clickControl(undecided);
	await app.until("document.querySelector('.session-choices')");
	assert.equal(
		await app.evaluate(
			`document.querySelectorAll('${options}:checked').length`,
		),
		0,
	);
	await click("미리보기로", ".session-heading button");
	const editRow =
		"document.querySelector('.session-plan-table tr[data-file=old-copy]')";
	await clickControl(editRow + "?.querySelector('button')");
	await select("신작 보관 · 기존본 삭제 예정");
	await click("결정 후 미리보기", ".candidate-decision-actions button");
	await app.until("document.querySelector('.session-plan-table tbody tr')");
	await assertGroupedConsequence("new-copy", "old-copy");
	await app.until(
		"document.querySelector('.session-plan-table tr[data-file=new-copy]')?.textContent.includes('작가 장서에 보관')",
	);
	assert.deepEqual(domain(), before);
	await app.rpc("Emulation.setDeviceMetricsOverride", {
		width: 375,
		height: 760,
		deviceScaleFactor: 1,
		mobile: false,
	});
	assert(
		await app.evaluate("document.documentElement.scrollWidth <= innerWidth"),
	);
	await app.rpc("Emulation.setDeviceMetricsOverride", {
		width: 1440,
		height: 900,
		deviceScaleFactor: 1,
		mobile: false,
	});
	await chooseOption(app, "#plan-kind", "휴지통 이동 (1)");
	await app.until(
		previewRows +
			".length===1 && document.querySelector('.plan-work-count').textContent.includes('승인 대상 전체')",
	);
	await click("승인하고 적용");
	await app.until(
		"document.querySelector('.session-summary h2')?.textContent==='실행 결과'",
	);
	await app.until(
		"document.querySelector('.session-results')?.textContent.includes('완료')",
	);
	assert.equal(
		await app.evaluate(`Boolean(${button("이전 단계", stageActions)})`),
		false,
	);
	await captureScreen("results");
	const kept = db
		.prepare("SELECT collection,current_path FROM files WHERE id='new-copy'")
		.get();
	assert.equal(kept.collection, "favorite-artist");
	assert.equal(hash(kept.current_path), initialHashes.get("new-copy"));
	assert(!fs.existsSync(paths.get("old-copy")));
	assert(!fs.existsSync(paths.get("purge-me")));
	assert.equal(
		db
			.prepare(
				"SELECT count(*) n FROM stored_archive_trash WHERE file_id='purge-me'",
			)
			.get().n,
		0,
	);
	assert.equal(
		db
			.prepare(
				"SELECT position FROM series_members WHERE series_id='fountain' AND work_id='series-new'",
			)
			.get()?.position,
		2,
	);
	await reopen("staged-execution-restored", screeningReady);
	await click("실행 결과 보기");
	await app.until(
		"document.querySelector('.session-summary h2')?.textContent==='실행 결과'",
	);
	await click("검토 마치기");
	await app.until("document.querySelector('.review-screening')");
	await reopen("staged-execution-acknowledged");
	await app.until("document.querySelector('.review-screening')");
	assert.equal(
		db
			.prepare(
				"SELECT count(*) n FROM review_sessions WHERE status IN ('draft','approved') OR (status='complete' AND dismissed=0)",
			)
			.get().n,
		0,
	);
	console.log(
		JSON.stringify({
			ok: true,
			stageNavigationFromDetail: true,
			savedDecisionsSurviveStageNavigation: true,
			sharedStageActionsAtEveryWidth: true,
			screeningRestart: true,
			screeningWhileDraftOpen: true,
			rightInspectorAndTagPreferences: true,
			compactPointerClickAndDoubleClick: true,
			previewFiltersAndSearch: true,
			pageZoomAndFocusReturn: true,
			artistStorageAfterApproval: true,
			draftPurgeRemovedFromScope: true,
			permanentDeletionConfirmed: true,
			previewTrashGrouped: true,
			damagedDuplicatesBlocked: true,
			pageDecodeRetry: true,
			restoredResultAcknowledged: true,
			detailRestart: true,
			candidateFocus: true,
			autoAdvancedCandidate: true,
			referredWithoutMetadata: true,
			undecidedCandidateEditable: true,
			previousStage: true,
			captures: area,
			differenceFilter: true,
			previewEdit: true,
			filesChecked: paths.size,
		}),
	);
} finally {
	await app?.stop();
	db.close();
}
