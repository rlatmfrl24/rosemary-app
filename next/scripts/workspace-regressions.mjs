import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import {
	area,
	binary,
	button,
	cli,
	closeRetentionDialog,
	delay,
	execute,
	fixtureProfile,
	hash,
	navigate,
	openDesktop,
	openEarlierRetention,
	scratch,
} from "./desktop-driver.mjs";

const result = { desktopSha256: hash(binary), cases: {} };
const check = (name, passed) => {
	result.cases[name] = Boolean(passed);
};
const call = async (directory, args) =>
	JSON.parse(
		(
			await execute(cli, [...args, "--data-dir", directory], {
				windowsHide: true,
			})
		).stdout,
	);
async function click(app, label, scope = "") {
	const selector = button(label, `${scope} button`);
	await app.until(
		`Boolean(${selector}) && !${selector}.matches(':disabled,[aria-disabled="true"]')`,
	);
	await app.evaluate(`${selector}.click()`);
}
async function input(app, selector, text) {
	await app.until(`document.querySelector(${JSON.stringify(selector)})`);
	await app.evaluate(
		`(()=>{const e=document.querySelector(${JSON.stringify(selector)});e.focus();e.select();})()`,
	);
	await app.rpc("Input.insertText", { text });
}
async function imported(name) {
	const profile = fixtureProfile(`${name}-source`);
	const directory = path.join(scratch, `${name}-data`);
	const preview = await call(directory, ["import-legacy", "preview", profile]);
	await call(directory, ["import-legacy", "apply", preview.importId]);
	return { profile, directory };
}
async function filenameArtistQuick() {
	const profile = fixtureProfile("filename-artist-source");
	const directory = path.join(scratch, "filename-artist-data");
	const books = path.join(profile, "books");
	const source = new DatabaseSync(path.join(profile, "crawler.sqlite"));
	const samples = [
		[4, "[파일명 작가] [원작] 하늘.zip", ""],
		[8, "[N／A] 정원 [N／A] (12345).zip", ""],
		[12, "[다른 이름] [원작] 별빛.zip", "테스트 작가"],
		[5, "[파일명 작가] [원작] 보관 작품.zip", ""],
		[16, "[N／A][N／A] 원제 표본 (12345).zip", ""],
	];
	const update = source.prepare(
		"UPDATE managed_library_files SET path_key=?,path=?,stamp=?,record_json=json_set(record_json,'$.local.artist',?) WHERE path=?",
	);
	const paths = samples.map(([number, name, artist]) => {
		const from = path.join(books, `${number}.zip`);
		const file = path.join(books, name);
		fs.renameSync(from, file);
		const s = fs.statSync(file, { bigint: true });
		update.run(
			file.toLowerCase(),
			file,
			[s.dev, s.ino, s.size, s.mtimeNs, s.ctimeNs].join(":"),
			artist,
			from,
		);
		return file;
	});
	source
		.prepare("DELETE FROM managed_library_files WHERE path NOT IN (?,?,?,?,?)")
		.run(...paths);
	const originalTitle = "[Oreco] 연재 표본 / 첫 번째 이야기";
	source
		.prepare("UPDATE managed_library_files SET source_json=? WHERE path=?")
		.run(
			JSON.stringify({
				sourceKind: "ehentai-api",
				galleryId: "12345",
				token: "0123456789",
				title: originalTitle,
				tags: [],
			}),
			paths[4],
		);
	source.close();
	const preview = await call(directory, ["import-legacy", "preview", profile]);
	await call(directory, ["import-legacy", "apply", preview.importId]);
	const db = new DatabaseSync(path.join(directory, "catalog.sqlite"), {
		readOnly: true,
	});
	const ids = paths.map(
		(file) =>
			db.prepare("SELECT id FROM files WHERE current_path=?").get(file).id,
	);
	db.close();
	const [candidate, placeholder, known, stored, original] = ids;
	await call(directory, [
		"curation",
		"artists",
		known,
		JSON.stringify(["테스트 작가"]),
	]);
	const series = await call(directory, [
		"curation",
		"series",
		"--new",
		"검수 중 변경 보호",
	]);
	await call(directory, ["curation", "membership", known, series.id, "1"]);
	await call(directory, ["curation", "propose", known, stored]);
	const archiveHashes = paths.map(hash);
	const quick = button("파일명에서 작가 찾기", ".book-detail button");
	const manage = button("작품 관리", ".book-detail button");
	const manager = ".review-organization-dialog[open]";
	const editor = `document.querySelector('${manager} input[aria-label="작품 작가"]')`;
	const quickManager = ".quick-curation-dialog[open]";
	const quickEditor = `document.querySelectorAll('${quickManager} .quick-metadata-form input')[1]`;
	const app = await openDesktop(directory, "filename-artist-quick");
	async function closeScreeningDetail() {
		const dialog = 'dialog[open][aria-label="작품 정보"]';
		if (await app.evaluate(`Boolean(document.querySelector('${dialog}'))`)) {
			await click(app, "상세 닫기", dialog);
			await app.until(`!document.querySelector('${dialog}')`);
		}
	}
	async function select(id, title) {
		await closeScreeningDetail();
		const row = `Array.from(document.querySelectorAll('.book-row')).find(b=>b.value===${JSON.stringify(id)})`;
		await app.until(`Boolean(${row})`);
		await app.evaluate(
			`(${row}.closest('li')?.querySelector('.screening-details') ?? ${row}).click()`,
		);
		await app.until(
			`document.querySelector('.book-detail h2')?.textContent===${JSON.stringify(title)}`,
		);
	}
	async function dismiss(dialog = manager) {
		for (const type of ["keyDown", "keyUp"]) {
			await app.rpc("Input.dispatchKeyEvent", {
				type,
				key: "Escape",
				code: "Escape",
				windowsVirtualKeyCode: 27,
			});
		}
		await app.until(`!document.querySelector('${dialog}')`);
	}
	try {
		await app.rpc("Emulation.setDeviceMetricsOverride", {
			width: 1440,
			height: 900,
			deviceScaleFactor: 1,
			mobile: false,
		});
		await navigate(app, "신작 검토");
		await select(known, "검증 도서 A012X");
		await click(app, "작가 표기 관리", ".book-detail");
		await app.until(`${editor}?.value==='테스트 작가'`);
		assert.equal(
			await app.evaluate(
				`Boolean(document.querySelector('${manager} [role=tablist], ${manager} .organization-comparison, ${manager} #curation-compare-target'))`,
			),
			false,
		);
		await dismiss();
		assert.equal(
			await app.evaluate(
				"Boolean(document.querySelector('.review-relationship-options'))",
			),
			false,
		);
		assert.equal(
			await app.evaluate(
				`Boolean(${button("시리즈 관리", ".book-detail button")})`,
			),
			false,
		);
		check("screeningRestrictsSeriesAndEditionChanges", true);
		assert.equal(await app.evaluate(`Boolean(${quick})`), false);
		await select(candidate, "검증 도서 A004X");
		assert(
			await app.evaluate(`Boolean(${quick})`),
			"작가 정보가 없는 작품 상세에 파일명에서 작가 찾기가 없습니다.",
		);
		await app.evaluate(`${quick}.focus(); ${quick}.click()`);
		await app.until(`${quickEditor}?.value==='파일명 작가'`);
		await dismiss(quickManager);
		await app.until(`document.activeElement===${quick}`);
		assert.deepEqual((await call(directory, ["show", candidate])).artists, []);

		const fromSource = await call(directory, ["show", original]);
		assert.deepEqual(fromSource.artists, []);
		assert.equal(fromSource.sources[0].originalTitle, originalTitle);
		await select(original, "검증 도서 A016X");
		await click(app, "파일명에서 작가 찾기", ".book-detail");
		await app.until(
			`Boolean(${quickEditor}) && document.querySelector('${quickManager} .quick-dialog-content')?.getAttribute('aria-busy')==='false'`,
		);
		assert.equal(await app.evaluate(`${quickEditor}.value`), "");
		assert(
			await app.evaluate(
				`document.querySelector('${quickManager}').textContent.includes('원본 메타데이터 출처')`,
			),
		);
		await dismiss(quickManager);
		assert.deepEqual((await call(directory, ["show", original])).artists, []);

		await select(placeholder, "검증 도서 A008X");
		await click(app, "파일명에서 작가 찾기", ".book-detail");
		await app.until(`${quickEditor}?.value===''`);
		await dismiss(quickManager);
		await closeScreeningDetail();

		await app.rpc("Emulation.setDeviceMetricsOverride", {
			width: 768,
			height: 720,
			deviceScaleFactor: 1,
			mobile: false,
		});
		await navigate(app, "장서");
		await select(stored, "검증 도서 A005X");
		await click(app, "파일명에서 작가 찾기", ".book-dialog[open]");
		await app.until(`${editor}?.value==='파일명 작가'`);
		await click(app, "작가 저장", manager);
		await app.until(
			"document.querySelector('.book-dialog[open] .review-artist-list')?.textContent.includes('파일명 작가')",
		);
		assert.equal(await app.evaluate(`Boolean(${quick})`), false);
		await dismiss();
		await app.until(`document.activeElement===${manage}`);
		assert.deepEqual((await call(directory, ["show", stored])).artists, [
			"파일명 작가",
		]);
		assert.deepEqual(paths.map(hash), archiveHashes);
		check("filenameArtistQuick", true);
	} finally {
		await app.stop();
	}
}
async function readExistingPreferences() {
	const profile = fixtureProfile("preferences-legacy");
	const directory = path.join(scratch, "preferences-data");
	const store = path.join(profile, "books");
	const favorites = path.join(profile, "Favorite");
	const artists = path.join(profile, "Favorite Artist");
	const artistShelf = path.join(artists, "테스트 작가");
	const previousStorage = path.join(profile, "previous-storage");
	fs.mkdirSync(artistShelf, { recursive: true });
	fs.mkdirSync(favorites);
	fs.mkdirSync(previousStorage);
	const settings = path.join(profile, "settings.json");
	fs.writeFileSync(
		settings,
		JSON.stringify({
			storePath: store,
			keepPath: favorites,
			favoriteArtistPath: artists,
		}),
	);
	const favorite = path.join(favorites, "이관 검증 작품.zip");
	const artistBook = path.join(artistShelf, "기존 작가 장서.zip");
	const broken = path.join(favorites, "손상된 표본.zip");
	fs.copyFileSync(path.join(store, "2.zip"), favorite);
	fs.copyFileSync(path.join(store, "3.zip"), artistBook);
	fs.writeFileSync(broken, "broken");
	const legacyDb = path.join(profile, "crawler.sqlite");
	const legacy = new DatabaseSync(legacyDb);
	const s = fs.statSync(artistBook, { bigint: true });
	legacy
		.prepare(
			"UPDATE managed_library_files SET path_key=?,path=?,stamp=? WHERE path=?",
		)
		.run(
			artistBook.toLowerCase(),
			artistBook,
			[s.dev, s.ino, s.size, s.mtimeNs, s.ctimeNs].join(":"),
			path.join(store, "3.zip"),
		);
	legacy.close();
	const protectedFiles = [
		settings,
		legacyDb,
		favorite,
		artistBook,
		broken,
		path.join(store, "0.zip"),
	];
	const before = protectedFiles.map(hash);
	const original = await call(directory, ["import-legacy", "preview", profile]);
	await call(directory, ["import-legacy", "apply", original.importId]);
	const storageBefore = await call(directory, ["storage", previousStorage]);
	const preview = await call(directory, [
		"import-legacy",
		"preferences-preview",
		profile,
	]);
	assert.equal(preview.issueCount, 1);
	assert(preview.issues[0].path.endsWith("손상된 표본.zip"));
	assert.equal(preview.storageRequiresReplace, true);
	assert.deepEqual(await call(directory, ["storage"]), storageBefore);
	assert.equal((await call(directory, ["list", "--favorites"])).total, 0);
	const report = await call(directory, [
		"import-legacy",
		"preferences-apply",
		preview.importId,
		"--replace-storage",
	]);
	assert.equal(report.importedArtists, 1);
	assert.equal(report.importedFavorites, 1);
	assert.equal(report.registeredArchives, 1);

	const app = await openDesktop(directory, "existing-preferences");
	try {
		await navigate(app, "장서");
		await click(app, "즐겨찾기", ".page-tabs");
		await app.until(
			"document.querySelector('.library-browser')?.dataset.total==='1' && document.querySelector('.catalog-card-list')?.textContent.includes('이관 검증 작품')",
		);
		await click(app, "작가/서클", ".page-tabs");
		await app.until(
			"document.querySelector('.creator-profile h2')?.textContent==='테스트 작가' && document.querySelector('.creator-follow')?.getAttribute('aria-pressed')==='true'",
		);
		await click(app, "작가 등록 작품 보기");
		await app.until(
			"document.querySelector('.library-group-filter')?.textContent.includes('테스트 작가')",
		);
		await navigate(app, "설정", "경로");
		await app.until(
			`document.querySelector('input[aria-label="관리 저장소"]')?.value===${JSON.stringify(store)}`,
		);
		const db = new DatabaseSync(path.join(directory, "catalog.sqlite"), {
			readOnly: true,
		});
		const incoming = db
			.prepare("SELECT id FROM files WHERE current_path=?")
			.get(path.join(store, "0.zip")).id;
		db.close();
		await call(directory, ["review", incoming, "keep"]);
		const plan = await call(directory, ["retention", "preview", incoming]);
		const target = plan.items[0].targetPath.replace(/^\\\\\?\\/, "");
		assert(
			path.relative(store, target).length &&
				!path.relative(store, target).startsWith(".."),
		);
		assert.deepEqual(protectedFiles.map(hash), before);
		check("existingPreferencesAndStorageRemainReachable", true);
	} finally {
		await app.stop();
	}
}
async function emptyRandom() {
	const directory = path.join(scratch, "empty-regression-data");
	await call(directory, ["status"]);
	const app = await openDesktop(directory, "empty-regressions");
	try {
		await navigate(app, "랜덤 재검토");
		await app.until(
			"document.querySelector('.random-review')?.getAttribute('aria-busy')==='false'",
		);
		check(
			"emptyRandomHasNoBook",
			await app.evaluate("!document.querySelector('.random-book')"),
		);
	} finally {
		await app.stop();
	}
}
async function assertShelfScrolling(app) {
	await app.until(
		"document.querySelectorAll('.shelf-work-card img').length===8 && Array.from(document.querySelectorAll('.shelf-work-card img')).every(img=>img.complete&&img.naturalWidth>0)",
	);
	for (const [width, height] of [
		[1440, 700],
		[768, 600],
		[375, 600],
	]) {
		await app.rpc("Emulation.setDeviceMetricsOverride", {
			width,
			height,
			deviceScaleFactor: 1,
			mobile: false,
		});
		const layout = await app.evaluate(`(() => {
			const workspace = document.querySelector('.workspace-content');
			const shelf = workspace.querySelector('.shelf-browser');
			const list = shelf.querySelector('.shelf-directory-list');
			const covers = shelf.querySelector('.shelf-work-grid');
			const controls = Array.from(shelf.querySelectorAll('.shelf-directory-header,.shelf-preview-header,.shelf-pagination'));
			const rect = (element) => element.getBoundingClientRect();
			const bottom = rect(workspace).bottom - parseFloat(getComputedStyle(workspace).paddingBottom);
			const positions = controls.map(control => rect(control).top);
			list.scrollTop = list.scrollHeight;
			const coversStayed = covers.scrollTop === 0;
			const listPosition = list.scrollTop;
			covers.scrollTop = covers.scrollHeight;
			const result = {
				tab: shelf.getAttribute('aria-label'),
				fillsWorkspace: Math.abs(rect(shelf).bottom - bottom) <= 1,
				outerOverflow: workspace.scrollHeight - workspace.clientHeight,
				documentOverflow: document.scrollingElement.scrollHeight - document.scrollingElement.clientHeight,
				scrollsIndependently: coversStayed && covers.scrollTop > 0 && listPosition > 0 && list.scrollTop === listPosition,
				controlsVisible: controls.every((control, index) => rect(control).top === positions[index] && rect(control).bottom <= bottom + 1),
				userScrollable: [list, covers].every(element => ['auto', 'scroll'].includes(getComputedStyle(element).overflowY)),
			};
			list.scrollTop = 0;
			covers.scrollTop = 0;
			return result;
		})()`);
		assert(
			layout.fillsWorkspace &&
				layout.outerOverflow <= 1 &&
				layout.documentOverflow <= 1 &&
				layout.scrollsIndependently &&
				layout.controlsVisible &&
				layout.userScrollable,
			`Shelf panels keep scrolling inside the lists at ${width}×${height}: ${JSON.stringify(layout)}`,
		);
	}
}
async function assertCreatorScrolling(app) {
	await app.until(
		"document.querySelectorAll('.creator-entry strong').length===17 && document.querySelectorAll('.creator-section').length===2",
	);
	for (const width of [1440, 768, 375]) {
		await app.rpc("Emulation.setDeviceMetricsOverride", {
			width,
			height: 600,
			deviceScaleFactor: 1,
			mobile: false,
		});
		if (width <= 850) {
			await app.until(
				"Boolean(document.querySelector('.creator-dir-head button'))",
			);
			await click(app, "서가 선택");
		}
		await app.until("Boolean(document.querySelector('.creator-list'))");
		const layout = await app.evaluate(`(()=>{
            const list=document.querySelector('.creator-list'),panel=document.querySelector('.creator-panel'),workspace=document.querySelector('.workspace-content');
            const start=panel.scrollTop;
            list.scrollTop=list.scrollHeight;
            const independent=list.scrollTop>0 && panel.scrollTop===start;
            const before=list.scrollTop;
            panel.scrollTop=panel.scrollHeight;
            const result=independent&&panel.scrollTop>0&&list.scrollTop===before&&workspace.scrollHeight<=workspace.clientHeight+1&&document.documentElement.scrollWidth<=innerWidth+1;
            list.scrollTop=0;panel.scrollTop=0;return result;
        })()`);
		assert(layout, `작가 목록과 작품 목록 독립 스크롤 ${width}px`);
		if (width <= 850) await click(app, "목록 접기");
	}
}
async function libraryState() {
	const { directory } = await imported("state-regressions");
	const db = new DatabaseSync(path.join(directory, "catalog.sqlite"));
	db.exec(
		"INSERT INTO work_favorites SELECT e.work_id FROM editions e JOIN files f ON f.edition_id=e.id WHERE f.collection='store' ORDER BY e.work_id LIMIT 1",
	);
	const insert = db.prepare(
		"INSERT INTO book_series(id,name,name_key) VALUES(?,?,?)",
	);
	for (let i = 0; i < 53; i++)
		insert.run(`series${i}`, `Shelf ${i}`, `shelf ${i}`);
	const archived = db
		.prepare(
			"SELECT f.id, coalesce(w.manual_title,w.display_title) title FROM files f JOIN editions e ON e.id=f.edition_id JOIN works w ON w.id=e.work_id WHERE f.collection='store' ORDER BY f.id LIMIT 10",
		)
		.all();
	for (const [index, book] of archived.entries())
		await call(directory, [
			"curation",
			"membership",
			book.id,
			"series0",
			String(index + 1),
		]);
	const follow = db.prepare("INSERT INTO followed_artists VALUES(?,?)");
	for (let index = 0; index < 16; index++)
		follow.run(`관심 작가 ${index}`, `관심 작가 ${index}`);
	await call(directory, ["personal", "follow", "테스트 작가", "on"]);
	const app = await openDesktop(directory, "state-regressions");
	try {
		await navigate(app, "장서");
		await click(app, "즐겨찾기", ".page-tabs");
		await app.until(
			"document.querySelector('.library-browser')?.dataset.total==='1'",
		);
		if (
			await app.evaluate(
				"Boolean(document.querySelector('input[aria-label=\"즐겨찾기만 보기\"]'))",
			)
		) {
			await app.evaluate(
				"document.querySelector('input[aria-label=\"즐겨찾기만 보기\"]').click()",
			);
			await delay(350);
		}
		check(
			"favoriteTabMatchesFilter",
			await app.evaluate(
				"!Array.from(document.querySelectorAll('.page-tabs [role=tab]')).some(b=>b.getAttribute('aria-label')==='즐겨찾기' && b.getAttribute('aria-selected')==='true') || document.querySelector('.library-browser').dataset.total==='1'",
			),
		);
		await click(app, "작가/서클", ".page-tabs");
		await assertCreatorScrolling(app);
		check("artistShelfScrollStaysInsidePanels", true);
		await click(app, "전체 시리즈");
		await app.until(
			'document.querySelector("#library-tab-artists")?.getAttribute("aria-selected")==="true"',
		);
		await input(app, "section[aria-label='시리즈 목록'] input", "Shelf");
		await click(app, "찾기");
		await app.until(
			"document.querySelectorAll('.series-shelves .shelf-entry').length===50",
		);
		await assertShelfScrolling(app);
		check("seriesShelfScrollStaysInsidePanels", true);
		await click(app, "권별 보기");
		const volumeRows = '[aria-label="시리즈 권별 작품"] tbody tr';
		await app.until(
			`document.querySelectorAll(${JSON.stringify(volumeRows)}).length===10`,
		);
		const last = archived[9];
		const lastBook = `document.querySelector('[data-file-id="${last.id}"]')`;
		assert.equal(
			await app.evaluate(
				`${lastBook}.closest('tr').querySelector('.creator-position').textContent`,
			),
			"10",
		);
		await app.evaluate(`${lastBook}.click()`);
		await app.until(
			`document.querySelector('.book-detail h2')?.textContent===${JSON.stringify(last.title)}`,
		);
		if (
			await app.evaluate(
				"Boolean(document.querySelector('.book-dialog .detail-close'))",
			)
		)
			await click(app, "상세 닫기");
		await click(app, "전체 시리즈로 돌아가기");
		await app.until(lastBook);
		assert.equal(
			await app.evaluate("document.querySelector('.shelf-search input').value"),
			"Shelf",
		);
		await click(app, "닫기", '[aria-label="시리즈 권별 작품"]');
		assert.equal(
			await app.evaluate(
				'document.querySelector("#library-tab-series") === null',
			),
			true,
		);
		check("allSeriesOpensVolumesBeyondTheCoverPreviewAndReturns", true);
		await app.evaluate(`${button("다음 페이지로 이동")}.click()`);
		await app.until(
			"document.querySelectorAll('.series-shelves .shelf-entry').length===3",
		);
		await navigate(app, "수집·다운로드");
		await navigate(app, "장서");
		await delay(350);
		check(
			"seriesSearchAndPagePersist",
			await app.evaluate(
				"document.querySelector('section[aria-label=\"시리즈 목록\"] input')?.value==='Shelf' && document.querySelectorAll('.series-shelves .shelf-entry').length===3",
			),
		);
	} finally {
		db.close();
		await app.stop();
	}
}
async function staleRetentionHistory() {
	const { directory } = await imported("history-regression");
	const db = new DatabaseSync(path.join(directory, "catalog.sqlite"), {
		readOnly: true,
	});
	const ids = db
		.prepare("SELECT id FROM files WHERE collection='new' ORDER BY id LIMIT 2")
		.all()
		.map((r) => r.id);
	const store = path.join(scratch, "history-store");
	fs.mkdirSync(store);
	await call(directory, ["storage", store]);
	for (const id of ids) await call(directory, ["review", id, "keep"]);
	let app = await openDesktop(directory, "history-regression");
	try {
		await openEarlierRetention(app);
		await click(app, "보관 계획 확인");
		await app.until("document.querySelector('.retention-preview')");
		const original = db
			.prepare("SELECT id FROM retention_batches ORDER BY rowid DESC LIMIT 1")
			.get().id;
		await closeRetentionDialog(app);
		await call(directory, ["review", ids[0], "discard"]);
		await app.stop();
		app = await openDesktop(directory, "history-regression-restart");
		await openEarlierRetention(app);
		await app.until(
			"Array.from(document.querySelectorAll('.retention-panel summary')).some(e=>e.textContent==='최근 보관 계획')",
		);
		await app.evaluate(
			"Array.from(document.querySelectorAll('details')).find(e=>e.querySelector('summary')?.textContent==='최근 보관 계획').open=true",
		);
		await app.evaluate(
			"Array.from(document.querySelectorAll('.retention-panel details button')).find(b=>b.textContent.includes('승인 전 계획')).click()",
		);
		await app.until("document.querySelector('.retention-preview')");
		const latest = db
			.prepare("SELECT id FROM retention_batches ORDER BY rowid DESC LIMIT 1")
			.get().id;
		check(
			"historyRebuildsPreparedPlan",
			latest !== original &&
				(await app.evaluate(
					"document.querySelectorAll('.retention-items tbody tr').length===1",
				)),
		);
	} finally {
		db.close();
		await app.stop();
	}
}
async function seriesApproval() {
	const { directory } = await imported("series-approval");
	const filename = path.join(directory, "catalog.sqlite");
	const seed = new DatabaseSync(filename);
	const sample = seed
		.prepare(
			"SELECT e.work_id,f.current_path FROM files f JOIN editions e ON e.id=f.edition_id WHERE f.collection='store' ORDER BY f.id LIMIT 8",
		)
		.all();
	const update = seed.prepare("UPDATE works SET manual_title=? WHERE id=?");
	const titles = [
		"소나무 길 Vol. 10",
		"소나무 길 1권",
		"소나무 길 02권",
		"낮은 구름 1편",
		"낮은 구름 2편",
		"중복 묶음 1화",
		"중복 묶음 01화",
		"중복 묶음 2화",
	];
	for (const [index, book] of sample.entries())
		update.run(titles[index], book.work_id);
	seed.close();
	const originalFiles = sample.map(({ current_path }) => hash(current_path));
	const memberships = () => {
		const db = new DatabaseSync(filename, { readOnly: true });
		try {
			return db
				.prepare(
					"SELECT s.name,m.work_id,m.position FROM book_series s JOIN series_members m ON m.series_id=s.id ORDER BY s.name,m.position",
				)
				.all()
				.map((row) => ({ ...row }));
		} finally {
			db.close();
		}
	};
	let app = await openDesktop(directory, "series-approval");
	try {
		await navigate(app, "장서", "작가/서클");
		await click(app, "전체 시리즈");
		await app.until("document.querySelector('.series-shelves')");
		const candidateButton = button("시리즈 후보 찾기");
		assert.equal(
			await app.evaluate(`Boolean(${candidateButton})`),
			false,
			"Series candidate discovery belongs in curation",
		);
		await navigate(app, "작품 정리", "정보 보완");
		assert.equal(await app.evaluate(`Boolean(${candidateButton})`), false);
		await navigate(app, "작품 정리", "시리즈");
		await click(app, "시리즈 후보 찾기");
		await app.until(
			"Array.from(document.querySelectorAll('.quick-candidate-table tbody tr')).some(row=>row.textContent.includes('중복 묶음'))",
		);
		await app.evaluate(
			"Array.from(document.querySelectorAll('.quick-candidate-table tbody tr')).find(row=>row.textContent.includes('중복 묶음')).querySelector('button').click()",
		);
		await app.until(
			"document.querySelector('.quick-curation-dialog')?.textContent.includes('같은 번호의 작품이 있습니다')",
		);
		assert.equal(
			await app.evaluate(`Boolean(${button("이 순서로 편입")})`),
			false,
		);
		await click(app, "닫기", "dialog[open]");
		assert.deepEqual(memberships(), []);
		await app.until(
			"Array.from(document.querySelectorAll('.quick-candidate-table tbody tr')).some(row=>row.textContent.includes('소나무 길'))",
		);
		await app.evaluate(
			"Array.from(document.querySelectorAll('.quick-candidate-table tbody tr')).find(row=>row.textContent.includes('소나무 길')).querySelector('button').click()",
		);
		await app.until(
			"document.querySelector('ol[aria-label=\"편입 후 순서\"] li')",
		);
		const shown = await app.evaluate(
			"Array.from(document.querySelectorAll('ol[aria-label=\"편입 후 순서\"] li'), row=>[Number(row.children[0].textContent),row.children[1].textContent])",
		);
		assert.deepEqual(shown, [
			[1, titles[1]],
			[2, titles[2]],
			[10, titles[0]],
		]);
		await click(app, "이 순서로 편입");
		await app.until(
			"document.querySelector('.quick-curation-dialog')?.textContent.includes('처리 완료')",
		);
		assert.deepEqual(
			memberships(),
			[1, 2, 0].map((index, order) => ({
				name: "소나무 길",
				work_id: sample[index].work_id,
				position: [1, 2, 10][order],
			})),
		);
		await app.stop();
		app = await openDesktop(directory, "series-approval-restart");
		await navigate(app, "장서", "작가/서클");
		await click(app, "전체 시리즈");
		await app.until(
			"document.querySelector('.shelf-preview-title')?.textContent.includes('소나무 길 · 작품 3개')",
		);
		assert.deepEqual(
			sample.map(({ current_path }) => hash(current_path)),
			originalFiles,
		);
		check("seriesApprovalPersistsOnlySelectedCandidate", true);
	} finally {
		await app.stop();
	}
}
async function restoreContext() {
	const profile = fixtureProfile("restore-regression-source");
	const directory = path.join(scratch, "restore-regression-data");
	await call(directory, ["status"]);
	const db = new DatabaseSync(path.join(directory, "catalog.sqlite"));
	const restored = {
		cursorUrl: "https://e-hentai.org/g/100/aaaaaaaaaa/",
		downloadRoot: path.join(profile, "books"),
		downloaderDir: path.join(scratch, "backup-downloader"),
		preferred: ["other:restored"],
		excluded: [],
		autoStart: true,
	};
	db.prepare("INSERT INTO app_settings(key,value) VALUES('intake',?)").run(
		JSON.stringify(restored),
	);
	const backup = await call(directory, ["backup"]);
	const preview = await call(directory, ["import-legacy", "preview", profile]);
	await call(directory, ["import-legacy", "apply", preview.importId]);
	const oldRoot = path.join(scratch, "old-downloads");
	fs.mkdirSync(oldRoot);
	db.prepare("UPDATE app_settings SET value=? WHERE key='intake'").run(
		JSON.stringify({
			...restored,
			downloadRoot: oldRoot,
			downloaderDir: oldRoot,
			preferred: ["other:old"],
			autoStart: false,
		}),
	);
	const app = await openDesktop(directory, "restore-regressions");
	try {
		await navigate(app, "랜덤 재검토");
		await app.until("document.querySelector('.random-book')");
		await navigate(app, "설정", "백업·복원");
		await input(app, "input[aria-label='복원할 백업']", backup.path);
		await input(
			app,
			"textarea[aria-label='현재 파일 폴더']",
			path.join(profile, "books"),
		);
		await click(app, "백업과 파일 대조");
		await app.until(
			"document.querySelector('.recovery-result')?.dataset.state==='prepared'",
		);
		await click(app, "선택한 연결로 복원 승인");
		await app.until(
			"document.querySelector('.recovery-result')?.dataset.state==='applied'",
		);
		await navigate(app, "장서");
		await delay(300);
		check(
			"restoreCompletionRemainsReachable",
			await app.evaluate(
				"Array.from(document.querySelectorAll('.workspace-jobs button')).some(b=>b.textContent.includes('복원')&&b.textContent.includes('완료'))",
			),
		);
		await navigate(app, "설정", "수집 조건");
		await delay(300);
		check(
			"restoredIntakeDraftMatchesCatalog",
			await app.evaluate(
				"document.querySelector('.settings-page textarea').value==='other:restored' && !document.querySelector('.settings-page input[type=checkbox]').checked",
			),
		);
		await navigate(app, "설정", "경로");
		check(
			"restoreKeepsLocalDownloaderPath",
			await app.evaluate(
				`Array.from(document.querySelectorAll('.settings-page label')).find(e=>e.textContent.startsWith('외부 다운로더 설치 폴더')).control.value===${JSON.stringify(oldRoot)}`,
			),
		);
		await navigate(app, "랜덤 재검토");
		await delay(400);
		check(
			"removedRandomBookIsNotActionable",
			await app.evaluate("!document.querySelector('.random-book')"),
		);
		await navigate(app, "수집·다운로드");
		check(
			"restoreDoesNotAutoStart",
			await app.evaluate(
				`Boolean(${button("수집 시작", ".intake-toolbar button")}) && !${button("중단", ".intake-toolbar button")}`,
			),
		);
	} finally {
		db.close();
		await app.stop();
	}
}
try {
	await filenameArtistQuick();
	await readExistingPreferences();
	await emptyRandom();
	await libraryState();
	await seriesApproval();
	await staleRetentionHistory();
	await restoreContext();
	assert(
		Object.values(result.cases).every(Boolean),
		JSON.stringify(result.cases),
	);
	result.verdict = "PASS";
} catch (e) {
	result.verdict = "FAIL";
	result.error = e.stack ?? String(e);
	process.exitCode = 1;
} finally {
	fs.writeFileSync(
		path.join(area, "workspace-regressions.json"),
		JSON.stringify(result, null, 2),
	);
	console.log(JSON.stringify({ evidence: area, ...result }));
}
