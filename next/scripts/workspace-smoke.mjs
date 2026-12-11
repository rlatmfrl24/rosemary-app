import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import {
	area,
	binary,
	button,
	cli,
	execute,
	fieldSelector,
	fixtureProfile,
	hash,
	navigate,
	openDesktop,
	scratch,
} from "./desktop-driver.mjs";

const directory = path.join(scratch, "workspace-data");
const profile = fixtureProfile("workspace-legacy");
const call = async (args) =>
	JSON.parse(
		(
			await execute(cli, [...args, "--data-dir", directory], {
				windowsHide: true,
			})
		).stdout,
	);
await call(["status"]);
let app;
let db;
const result = { desktopSha256: hash(binary) };
try {
	app = await openDesktop(directory, "workspace");
	await app.until("document.querySelector('.workspace-nav')", 20);
	await app.until(
		"document.querySelector('.intake-pagination') && document.querySelector('.header-count')",
	);
	await app.until(
		"performance.getEntriesByType('resource').some(e=>new URL(e.name).pathname==='/has_unfinished_review')",
	);
	const startupCommands = await app.evaluate(
		"performance.getEntriesByType('resource').map(e=>new URL(e.name)).filter(url=>url.hostname==='ipc.localhost').map(url=>url.pathname.slice(1)).sort()",
	);
	assert.deepEqual(startupCommands, [
		"catalog_overview",
		"has_unfinished_review",
		"intake_status",
		"plugin%3Aevent%7Clisten",
	]);
	assert.equal(
		await app.evaluate(
			"document.querySelector('.workspace-page')?.dataset.page",
		),
		"intake",
	);
	assert.equal(
		await app.evaluate(
			"document.querySelector('.intake-panel input, .intake-panel textarea')!==null",
		),
		false,
	);
	assert.equal(
		await app.evaluate("document.querySelector('.library-browser')!==null"),
		false,
	);

	const click = async (text, scope = "") => {
		const e = button(text, `${scope} button`);
		await app.until(
			`Boolean(${e})&&!${e}.matches(':disabled,[aria-disabled="true"]')`,
		);
		await app.evaluate(`${e}.click()`);
	};
	const launch = button("다운로더 실행", ".intake-toolbar button");
	assert(
		await app.evaluate(
			`${launch}?.matches(':enabled:not([aria-disabled="true"])')`,
		),
		"다운로더 실행 is available without a collection cursor or pending items",
	);
	await click("다운로더 실행", ".intake-toolbar");
	await app.until(
		"document.querySelector('.intake-summary')?.textContent.includes('다운로더 실행 요청 완료') || document.querySelector('.intake-panel [role=alert]')?.textContent.includes('Hitomi Downloader 실행 파일이 있는 설치 폴더')",
	);
	const manualLaunchStatus = await call(["intake", "status"]);
	assert.equal(manualLaunchStatus.run, null);
	assert.equal(manualLaunchStatus.total, 0);
	result.standaloneDownloaderLaunch = true;

	const nav = (page) => navigate(app, page);
	const fill = async (label, value) => {
		const selector = await fieldSelector(app, label);
		await app.evaluate(
			`(()=>{const e=document.querySelector(${JSON.stringify(selector)});e.focus();e.select();})()`,
		);
		await app.rpc("Input.insertText", { text: value });
	};
	assert.equal(
		await app.evaluate("Boolean(document.querySelector('.onboarding'))"),
		false,
	);
	await click("경로 설정", ".intake-panel");
	await app.until(
		"document.querySelector('.settings-page')?.dataset.section==='paths'",
	);
	assert.deepEqual(
		await app.evaluate(
			"Array.from(document.querySelectorAll('.page-tabs [role=tab]'), tab=>tab.getAttribute('aria-label'))",
		),
		["경로", "수집 조건", "알림", "백업·복원"],
	);
	for (const [section, headings] of [
		["경로", ["다운로드", "보관", "반디뷰", "카탈로그"]],
		["수집 조건", ["수집 기준", "태그"]],
		["알림", ["다운로드 알림"]],
		["백업·복원", ["카탈로그 백업", "파일 대조·복원"]],
	]) {
		await navigate(app, "설정", section);
		const headingsInView =
			"Array.from(document.querySelectorAll('.settings-page h2'), heading=>heading.textContent.trim())";
		await app.until(`${headingsInView}.length>=${headings.length}`);
		assert.deepEqual(
			(await app.evaluate(headingsInView)).slice(0, headings.length),
			headings,
		);
	}
	const removed = await app.rpc("Runtime.evaluate", {
		expression: `window.__TAURI_INTERNALS__.invoke('legacy_import_status',{importId:'removed-feature'}).then(()=>'',error=>String(error))`,
		awaitPromise: true,
		returnByValue: true,
	});
	assert.match(removed.result.value, /not found/i);

	// Supply existing books through the maintenance CLI to exercise the library.
	execFileSync(
		"python",
		[
			"-c",
			`import zipfile,os,sys
p=sys.argv[1]; f=os.path.join(p,'books','0.zip')
with zipfile.ZipFile(f,'a',compression=zipfile.ZIP_STORED) as z:z.writestr('padding.bin',bytes(128*1024*1024))`,
			profile,
		],
		{ windowsHide: true },
	);

	const bigFile = path.join(profile, "books", "0.zip");
	const bigStat = fs.statSync(bigFile, { bigint: true });
	const source = new DatabaseSync(path.join(profile, "crawler.sqlite"));
	source
		.prepare("UPDATE managed_library_files SET stamp=? WHERE path=?")
		.run(
			[
				bigStat.dev,
				bigStat.ino,
				bigStat.size,
				bigStat.mtimeNs,
				bigStat.ctimeNs,
			].join(":"),
			bigFile,
		);
	source.close();

	const preview = await call(["import-legacy", "preview", profile]);
	await call(["import-legacy", "apply", preview.importId]);
	db = new DatabaseSync(path.join(directory, "catalog.sqlite"));
	const settingsRecord = db.prepare(
		"SELECT value FROM app_settings WHERE key='intake'",
	);
	const readSettings = () => JSON.parse(settingsRecord.get().value);
	const fieldValue = async (label) =>
		app.evaluate(
			`document.querySelector(${JSON.stringify(await fieldSelector(app, label))}).value`,
		);
	const save = async (label) => {
		await click(label, ".settings-page");
		await app.until(
			`${button(label)}?.matches(':enabled:not([aria-disabled="true"])')`,
		);
	};
	const books = path.join(profile, "books");
	const cursor = "https://e-hentai.org/g/100/aaaaaaaaaa/";
	await navigate(app, "설정", "수집 조건");
	assert(
		!(await app.evaluate(`Boolean(${button("기존 수집 기준·태그 불러오기")})`)),
	);
	await fill("마지막 수집 작품 URL", cursor);
	await fill("선호 태그", "other:workspace");
	await navigate(app, "설정", "경로");
	await fill("다운로드 폴더", books);
	await fill("외부 다운로더 설치 폴더", profile);
	await save("다운로드 경로 저장");
	assert.equal(readSettings().cursorUrl, "");
	assert.deepEqual(readSettings().preferred, []);

	const unsavedRoot = path.join(scratch, "unsaved-download-folder");
	await fill("다운로드 폴더", unsavedRoot);
	await navigate(app, "설정", "수집 조건");
	await nav("장서");
	await nav("설정");
	assert.equal(await fieldValue("마지막 수집 작품 URL"), cursor);
	assert.equal(await fieldValue("선호 태그"), "other:workspace");
	await save("수집 조건 저장");
	const settings = readSettings();
	assert.equal(settings.cursorUrl, cursor);
	assert.deepEqual(settings.preferred, ["other:workspace"]);
	assert.equal(settings.downloadRoot.replace(/^\\\\\?\\/, ""), books);
	await navigate(app, "설정", "경로");
	assert.equal(await fieldValue("다운로드 폴더"), unsavedRoot);
	await navigate(app, "설정", "수집 조건");

	settings.cursorUrl = "https://e-hentai.org/g/101/bbbbbbbbbb/";
	db.prepare("UPDATE app_settings SET value=? WHERE key='intake'").run(
		JSON.stringify(settings),
	);
	await fill("선호 태그", "other:updated");
	await save("수집 조건 저장");
	assert.equal(
		readSettings().cursorUrl,
		settings.cursorUrl,
		"unchanged cursor draft must not overwrite latest cursor",
	);
	await app.stop();
	app = await openDesktop(directory, "workspace-settings-restart");
	await navigate(app, "설정", "경로");
	await app.until(
		`document.querySelector('.storage-info code')?.textContent===${JSON.stringify(path.join(directory, "catalog.sqlite"))}`,
	);
	assert.equal(await fieldValue("다운로드 폴더"), books);
	assert.equal(await fieldValue("외부 다운로더 설치 폴더"), profile);
	await navigate(app, "설정", "수집 조건");
	assert.equal(await fieldValue("마지막 수집 작품 URL"), settings.cursorUrl);
	assert.equal(await fieldValue("선호 태그"), "other:updated");
	await nav("장서");
	await app.until(
		"document.querySelector('.library-browser')?.getAttribute('aria-busy')==='false'",
	);
	assert.equal(
		await app.evaluate(
			"document.querySelector('.library-browser').dataset.total",
		),
		"48",
	);
	await app.evaluate("document.querySelector('.book-row').click()");
	await app.until("document.querySelector('.book-detail h2')");
	const selected = await app.evaluate(
		"document.querySelector('.book-row.selected')?.value",
	);
	await nav("신작 검토");
	await app.until(
		"document.querySelector('.review-screening')?.getAttribute('aria-busy')==='false' && document.querySelector('.screening-work')",
	);
	assert.equal(
		await app.evaluate(
			"document.querySelector('.review-screening h2').textContent",
		),
		"신작 전체 검수",
	);
	await nav("장서");
	await app.until("document.querySelector('.book-detail h2')");
	assert.equal(
		await app.evaluate("document.querySelector('.book-row.selected')?.value"),
		selected,
	);
	for (const width of [375, 768, 1440]) {
		await app.rpc("Emulation.setDeviceMetricsOverride", {
			width,
			height: 950,
			deviceScaleFactor: 1,
			mobile: false,
		});
		if (width < 1024) {
			await app.evaluate("document.querySelector('.book-row').click()");
			await app.until("document.querySelector('.book-dialog[open]')");
			const detailShot = await app.rpc("Page.captureScreenshot", {
				format: "png",
			});
			fs.writeFileSync(
				path.join(area, `workspace-detail-${width}.png`),
				Buffer.from(detailShot.data, "base64"),
			);
			await click("상세 닫기");
			await app.until("document.activeElement?.classList.contains('book-row')");
		}
		assert(
			await app.evaluate("document.documentElement.scrollWidth<=innerWidth"),
		);
		const shot = await app.rpc("Page.captureScreenshot", { format: "png" });
		fs.writeFileSync(
			path.join(area, `workspace-${width}.png`),
			Buffer.from(shot.data, "base64"),
		);
	}
	await nav("랜덤 재검토");
	await app.until(
		"document.querySelector('.random-book')&&document.querySelector('.random-review').getAttribute('aria-busy')==='false'",
	);
	const random = await app.evaluate(
		"document.querySelector('.random-book').dataset.fileId",
	);
	const beforeRevisit = db
		.prepare("SELECT sum(presentations) n FROM random_review_progress")
		.get().n;
	await nav("장서");
	await nav("랜덤 재검토");
	assert.equal(
		await app.evaluate("document.querySelector('.random-book').dataset.fileId"),
		random,
	);
	assert.equal(
		db.prepare("SELECT sum(presentations) n FROM random_review_progress").get()
			.n,
		beforeRevisit,
	);

	// File moves are confined to the generated profile and stores in this run.
	await nav("신작 검토");
	await app.until(
		"document.querySelector('.review-screening')?.getAttribute('aria-busy')==='false' && document.querySelector('.screening-work')",
	);
	const moving = db
		.prepare(
			"SELECT id,current_path FROM files WHERE current_path LIKE '%\\0.zip'",
		)
		.get();
	const checksum = hash(moving.current_path);
	await nav("설정");
	await click("경로", ".page-tabs");
	const storeA = path.join(scratch, "workspace-store-a");
	const storeB = path.join(scratch, "workspace-store-b");
	fs.mkdirSync(storeA);
	fs.mkdirSync(storeB);
	await fill("관리 저장소", storeA);
	await click("저장소 적용");
	await app.until(
		"!document.querySelector('.storage-settings input').matches(':disabled,[aria-disabled=\"true\"]')",
	);
	await nav("신작 검토");
	await click("남은 작품 보관");
	const previewReady =
		"document.querySelector('.session-summary[aria-busy=false] .session-plan-table tbody tr')";
	await app.until(previewReady, 600);
	const latestPlan = () =>
		db
			.prepare(
				"SELECT id,state FROM staged_review_executions ORDER BY rowid DESC LIMIT 1",
			)
			.get();
	const firstPlan = latestPlan().id;
	await app.rpc("Emulation.setDeviceMetricsOverride", {
		width: 375,
		height: 825,
		deviceScaleFactor: 1,
		mobile: false,
	});
	assert(
		await app.evaluate(
			"document.querySelector('.session-summary').getBoundingClientRect().width<=innerWidth && document.documentElement.scrollWidth<=innerWidth",
		),
	);
	assert(
		await app.evaluate(
			"document.querySelector('.session-plan-table').textContent.includes('workspace-store-a')",
		),
	);
	await app.rpc("Emulation.setDeviceMetricsOverride", {
		width: 1440,
		height: 950,
		deviceScaleFactor: 1,
		mobile: false,
	});
	await nav("설정");
	await click("경로", ".page-tabs");
	await fill("관리 저장소", storeB);
	await click("저장소 적용");
	await app.until(
		"!document.querySelector('.storage-settings input').matches(':disabled,[aria-disabled=true]')",
	);
	await nav("신작 검토");
	await app.until("document.querySelector('.review-screening')");
	await click("이어서 검토");
	await app.until(previewReady);
	await click("승인하고 적용");
	await app.until(
		"document.querySelector('.session-plan-table .session-error')",
		600,
	);
	assert.equal(latestPlan().state, "prepared");
	assert(fs.existsSync(moving.current_path));
	assert.equal(fs.readdirSync(storeA).length, 0);
	assert.equal(fs.readdirSync(storeB).length, 0);
	await click("다시 비교", ".session-summary");
	await app.until(
		previewReady +
			" && document.querySelector('.session-plan-table').textContent.includes('workspace-store-b')",
		600,
	);
	const batch = latestPlan().id;
	assert.notEqual(batch, firstPlan);
	assert.equal(
		db
			.prepare("SELECT id FROM staged_review_executions WHERE id=?")
			.get(firstPlan),
		undefined,
	);
	assert.equal(
		db
			.prepare(
				"SELECT count(*) n FROM staged_review_results WHERE execution_id=?",
			)
			.get(firstPlan).n,
		0,
	);
	const planned = db
		.prepare(
			"SELECT count(*) n FROM staged_review_results WHERE execution_id=? AND status='pending'",
		)
		.get(batch).n;
	assert(planned > 0);
	db.exec("BEGIN IMMEDIATE");
	try {
		await click("승인하고 적용");
		await app.until(
			"document.querySelector('.session-summary')?.getAttribute('aria-busy')==='true'",
		);
		await nav("장서");
	} finally {
		db.exec("ROLLBACK");
	}
	const deadline = Date.now() + 120000;
	while (latestPlan().state !== "completed" && Date.now() < deadline) {
		if (latestPlan().state === "partial") break;
		await new Promise((resolve) => setTimeout(resolve, 100));
	}
	assert.equal(latestPlan().id, batch);
	assert.equal(latestPlan().state, "completed");
	assert.equal(
		db
			.prepare(
				"SELECT count(*) n FROM staged_review_results WHERE execution_id=? AND status='completed'",
			)
			.get(batch).n,
		planned,
	);
	const moved = db
		.prepare("SELECT current_path FROM files WHERE id=?")
		.get(moving.id).current_path;
	assert(!fs.existsSync(moving.current_path));
	assert.equal(hash(moved), checksum);
	assert(moved.includes("workspace-store-b"));
	result.backgroundRetention = {
		navigation: true,
		planReconfirmed: true,
		sha256: checksum,
		verifiedFileMove: true,
	};
	await nav("신작 검토");
	await app.until("document.querySelector('.review-screening')");
	await click("실행 결과 보기");
	await app.until("document.querySelector('.session-results')");
	assert.equal(
		await app.evaluate(
			"document.querySelectorAll('.session-results li').length",
		),
		planned,
	);
	await click("검토 마치기");
	await app.until("document.querySelector('.review-screening')");
	// Live crawl is opt-in and stopped before external dispatch.
	if (process.env.ROSEMARY_WORKSPACE_LIVE) {
		const idleCollectionButton = `["수집 시작", "이어서"].includes(document.querySelector(".intake-cycle")?.textContent)`;
		// Stop after the in-flight read-only crawl, before dispatch; no downloader submission.
		await nav("수집·다운로드");
		await click("수집 시작");
		await nav("신작 검토");
		assert(
			await app.evaluate(
				"!document.querySelector('.workspace-jobs')?.textContent.includes('수집·다운로드')",
			),
			"collector keeps its status in the intake view",
		);
		await nav("설정");
		await click("수집 조건", ".page-tabs");
		assert.equal(
			await app.evaluate(
				"document.querySelector('.settings-page fieldset')?.disabled",
			),
			true,
		);
		await nav("수집·다운로드");
		await click("중단");
		await app.until(idleCollectionButton, 600);
		const run = db
			.prepare("SELECT id,state FROM intake_runs ORDER BY rowid DESC LIMIT 1")
			.get();
		await nav("장서");
		await nav("수집·다운로드");
		assert.equal(db.prepare("SELECT count(*) n FROM intake_runs").get().n, 1);
		assert.equal(
			db
				.prepare(
					"SELECT count(*) n FROM intake_items WHERE state IN ('submitting','sent','downloading','ready')",
				)
				.get().n,
			0,
		);
		result.backgroundIntake = {
			navigation: true,
			settingsLocked: true,
			stoppedBeforeDispatch: true,
			run,
		};

		await nav("설정");
		await click("수집 조건", ".page-tabs");
		const point = await app.evaluate(
			"(()=>{const e=document.querySelector('.settings-page input[type=checkbox]');e.scrollIntoView({block:'center'});const r=e.getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2};})()",
		);
		await app.rpc("Input.dispatchMouseEvent", {
			type: "mousePressed",
			...point,
			button: "left",
			clickCount: 1,
		});
		await app.rpc("Input.dispatchMouseEvent", {
			type: "mouseReleased",
			...point,
			button: "left",
			clickCount: 1,
		});
		await click("수집 조건 저장");
		await app.until(
			"!document.querySelector('.settings-page fieldset').disabled",
		);
		for (
			let attempt = 0;
			attempt < 100 &&
			!JSON.parse(
				db.prepare("SELECT value FROM app_settings WHERE key='intake'").get()
					.value,
			).autoStart;
			attempt++
		)
			await new Promise((resolve) => setTimeout(resolve, 25));
		assert.equal(
			JSON.parse(
				db.prepare("SELECT value FROM app_settings WHERE key='intake'").get()
					.value,
			).autoStart,
			true,
		);
		await app.stop();
		app = await openDesktop(directory, "workspace-autostart");
		await app.until(
			`${button("중단", ".intake-toolbar button")}?.matches(':enabled:not([aria-disabled=true])')`,
		);
		await click("중단");
		await app.until(idleCollectionButton, 600);
		const pages = db
			.prepare("SELECT pages FROM intake_runs ORDER BY rowid DESC LIMIT 1")
			.get().pages;
		await nav("신작 검토");
		await nav("장서");
		await nav("수집·다운로드");
		assert.equal(
			await app.evaluate(idleCollectionButton),
			true,
			"revisiting intake must not auto-restart it",
		);
		assert.equal(
			db
				.prepare("SELECT pages FROM intake_runs ORDER BY rowid DESC LIMIT 1")
				.get().pages,
			pages,
		);
		result.autoStartOnce = true;
	}

	for (const width of [375, 768, 1440]) {
		await app.rpc("Emulation.setDeviceMetricsOverride", {
			width,
			height: 950,
			deviceScaleFactor: 1,
			mobile: false,
		});
		for (const page of [
			"수집·다운로드",
			"신작 검토",
			"장서",
			"랜덤 재검토",
			"작품 정리",
			"설정",
		]) {
			await nav(page);
			assert(
				await app.evaluate(
					"document.documentElement.scrollWidth<=innerWidth && document.querySelector('.workspace-content').scrollWidth<=document.querySelector('.workspace-content').clientWidth+1",
				),
				`page overflow ${page}/${width}`,
			);
		}
		for (const section of ["경로", "수집 조건", "알림", "백업·복원"]) {
			await navigate(app, "설정", section);
			assert(
				await app.evaluate(
					"document.querySelector('.workspace-content').scrollWidth<=document.querySelector('.workspace-content').clientWidth+1",
				),
				`settings overflow ${section}/${width}`,
			);
		}
	}

	result.workflows = {
		settingsGrouping: true,
		settingsPersistAcrossRestart: true,
		draft: true,
		freshCursor: true,
		independentViews: true,
		randomRevisitPreserved: true,
		layouts: [375, 768, 1440],
	};
	result.verdict = "PASS";
} catch (e) {
	result.verdict = "FAIL";
	result.error = e.stack ?? String(e);
	result.uiError = await app?.evaluate(
		"Array.from(document.querySelectorAll('[role=alert]')).map(e=>e.textContent).join(' | ')",
	);
	result.checkbox = await app?.evaluate(
		"document.querySelector('.settings-page input[type=checkbox]')?.checked",
	);
	process.exitCode = 1;
} finally {
	db?.close();
	await app?.stop();
	if (process.env.ROSEMARY_KEEP_VERIFICATION !== "1") {
		assert(
			!fs.readdirSync(scratch).some((name) => name.startsWith("webview-")),
			"Closed desktop runs must remove temporary WebView profiles",
		);
	}
	fs.writeFileSync(
		path.join(area, "workspace-result.json"),
		JSON.stringify(result, null, 2),
	);
	console.log(JSON.stringify({ evidence: area, ...result }));
}
