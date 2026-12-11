import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";

import {
	area,
	binary,
	button,
	chooseOption,
	cli,
	cliStatus,
	delay,
	execute,
	fieldSelector,
	fixtureProfile,
	hash,
	navigate,
	openDesktop,
	openEarlierRetention,
	openRevisionReview,
	root,
	scratch,
	switchRandomWork,
} from "./desktop-driver.mjs";

async function catalogStartupWhileLocked() {
	const directory = path.join(scratch, "locked-catalog");
	const before = await cliStatus(directory);
	const db = new DatabaseSync(path.join(directory, "catalog.sqlite"));
	db.exec(
		fs.readFileSync(
			path.join(root, "crates/core/tests/common/rollback_quick.sql"),
			"utf8",
		),
	);
	db.exec(
		"DROP TABLE random_review_progress; ALTER TABLE edition_artists DROP COLUMN inferred_from; PRAGMA user_version=14; BEGIN IMMEDIATE;",
	);
	let released = false;
	function release() {
		if (released) return;
		db.exec("COMMIT");
		db.close();
		released = true;
	}
	// Keep the competing transaction open beyond the former five-second timeout.
	const timer = setTimeout(release, 10_500);
	let instance;
	try {
		instance = await openDesktop(directory, "locked-catalog");
		const alerts =
			"Array.from(document.querySelectorAll('[role=alert]'), e=>e.textContent.trim())";
		assert.deepEqual(await instance.evaluate(alerts), []);
		await instance.until(
			"document.querySelector('.workspace-shell[data-ready=true]') && document.querySelector('.header-count')?.textContent==='0개 파일' && document.querySelector('.intake-pagination')",
		);
		assert(released);
		assert.deepEqual(await instance.evaluate(alerts), []);
		assert(
			await instance.evaluate(`(() => {
				const requests = performance.getEntriesByType('resource');
				const catalog = requests.find(e => e.name.endsWith('/catalog_overview'));
				const intake = requests.find(e => e.name.endsWith('/intake_status'));
				return !!catalog && !!intake && catalog.responseEnd <= intake.startTime;
			})()`),
			"intake must wait for the catalog to finish opening",
		);
		assert.deepEqual(await cliStatus(directory), before);
		return { openedAfterLock: true, intakeStartedAfterCatalog: true };
	} finally {
		clearTimeout(timer);
		release();
		if (instance) await instance.stop();
	}
}

async function pressKey(
	app,
	key,
	windowsVirtualKeyCode,
	modifiers = 0,
	autoRepeat = false,
) {
	for (const type of ["keyDown", "keyUp"]) {
		await app.rpc("Input.dispatchKeyEvent", {
			type,
			key,
			code: key,
			windowsVirtualKeyCode,
			modifiers,
			autoRepeat: type === "keyDown" && autoRepeat,
			text: type === "keyDown" && key === "Enter" ? "\r" : undefined,
		});
	}
}

async function buildViewerProbe(name) {
	const viewerPath = path.join(scratch, `${name}.exe`);
	const source = path.join(scratch, `${name}.rs`);
	const receipt = path.join(scratch, `${name}.opened`);
	fs.writeFileSync(
		source,
		`#![windows_subsystem = "windows"]
fn main() {
    let mut args = std::env::args_os().skip(1);
    let archive = args.next().expect("archive");
    assert!(args.next().is_none());
    let receipt = std::env::current_exe().unwrap().with_extension("opened");
    std::fs::write(receipt, archive.to_string_lossy().as_bytes()).unwrap();
}
`,
	);
	await execute("rustc", [source, "-o", viewerPath], { windowsHide: true });
	return { viewerPath, receipt };
}

async function assertViewerOpened(receipt, archive) {
	for (let attempt = 0; attempt < 40 && !fs.existsSync(receipt); attempt++)
		await delay(50);
	assert.equal(
		path.resolve(displayPathForCheck(fs.readFileSync(receipt, "utf8"))),
		path.resolve(displayPathForCheck(archive)),
	);
}

function pageDifference(scope, kind) {
	return `document.querySelector(${JSON.stringify(`${scope} .page-evidence [data-page-difference="${kind}"] dd`)})?.textContent.trim()`;
}

async function reviewFlow(directory) {
	const app = await openDesktop(directory, "review-retention");
	const db = new DatabaseSync(path.join(directory, "catalog.sqlite"), {
		readOnly: true,
	});
	try {
		const { id: first, current_path: original } = db
			.prepare(
				"SELECT id,current_path FROM files WHERE collection='new' AND current_path LIKE '%\\0.zip'",
			)
			.get();
		const originalHash = hash(original);
		await execute(cli, ["review", first, "keep", "--data-dir", directory], {
			windowsHide: true,
		});
		await navigate(app, "설정", "경로");
		const store = path.join(scratch, "review-store");
		fs.mkdirSync(store);
		await inputValue(app, 'input[aria-label="관리 저장소"]', store);
		await app.evaluate(`${button("저장소 적용")}.click()`);
		await app.until(
			`!${button("저장소 적용")}.matches(':disabled,[aria-disabled="true"]')`,
		);
		await openEarlierRetention(app);
		assert.equal(
			await app.evaluate(
				`${button("일괄 보관 승인")}?.closest('.retention-toolbar') && ${button("일괄 보관 승인")}.matches(':disabled,[aria-disabled="true"]')`,
			),
			true,
			"approval stays disabled in the toolbar until a plan is visible",
		);
		await app.evaluate(`${button("보관 계획 확인")}.click()`);
		await app.until("document.querySelector('.retention-preview')");
		assert.deepEqual(
			await app.evaluate(
				"Array.from(document.querySelectorAll('.retention-preview .retention-paths dt'), (label) => label.textContent)",
			),
			["출발지", "보관 경로"],
		);
		const prepared = db
			.prepare("SELECT id FROM retention_batches ORDER BY rowid DESC LIMIT 1")
			.get().id;
		await app.evaluate(`${button("계획 닫기")}.click()`);
		assert.equal(
			await app.evaluate("document.activeElement.textContent"),
			"보관 계획 확인",
			"closing preview restores focus",
		);
		assert.equal(
			hash(original),
			originalHash,
			"closing preview must not move files",
		);
		await app.evaluate(`${button("보관 계획 확인")}.click()`);
		await app.until("document.querySelector('.retention-preview')");
		await app.evaluate(`${button("일괄 보관 승인")}.click()`);
		await app.until(
			"document.querySelector('.retention-result')?.dataset.state==='completed'",
		);
		const file = db
			.prepare("SELECT current_path,collection FROM files WHERE id=?")
			.get(first);
		assert(!fs.existsSync(original));
		assert.equal(hash(file.current_path), originalHash);
		assert.equal(file.collection, "store");
		assert.equal(
			db.prepare("SELECT state FROM retention_batches WHERE id=?").get(prepared)
				.state,
			"prepared",
		);
		assert.equal(
			db.prepare("SELECT decision FROM file_reviews WHERE file_id=?").get(first)
				.decision,
			"keep",
		);
		for (const width of [375, 768, 1440]) {
			await app.rpc("Emulation.setDeviceMetricsOverride", {
				width,
				height: 900,
				deviceScaleFactor: 1,
				mobile: false,
			});
			assert(
				await app.evaluate(
					"document.documentElement.scrollWidth<=innerWidth+1",
				),
				`review layout at ${width}`,
			);
			const screen = await app.rpc("Page.captureScreenshot", { format: "png" });
			fs.writeFileSync(
				path.join(area, `review-${width}.png`),
				Buffer.from(screen.data, "base64"),
			);
		}
		return {
			fileId: first,
			original,
			destination: file.current_path,
			sha256: originalHash,
			previewCancellation: true,
		};
	} finally {
		db.close();
		await app.stop();
	}
}

async function mixedReviewFlow(directory) {
	const app = await openDesktop(directory, "mixed-review");
	await navigate(app, "장서");
	const db = new DatabaseSync(path.join(directory, "catalog.sqlite"), {
		readOnly: true,
		timeout: 5_000,
	});
	try {
		const candidates = db
			.prepare(
				"SELECT f.id,f.current_path,w.display_title AS title FROM files f JOIN editions e ON e.id=f.edition_id JOIN works w ON w.id=e.work_id WHERE f.collection='new' AND NOT EXISTS(SELECT 1 FROM file_reviews r WHERE r.file_id=f.id) ORDER BY w.display_title LIMIT 2",
			)
			.all();
		assert.equal(candidates.length, 2);
		for (const c of candidates) {
			await execute(cli, ["review", c.id, "keep", "--data-dir", directory], {
				windowsHide: true,
			});
		}
		const [healthy, missing] = candidates;
		const moved = path.join(scratch, "externally-moved-review.zip");
		const originalHash = hash(missing.current_path);
		fs.renameSync(missing.current_path, moved);
		await openEarlierRetention(app);
		assert.equal(
			await app.evaluate(
				"document.querySelectorAll('.retention-selection input[type=checkbox]').length",
			),
			2,
			"pending books must be individually selectable",
		);
		await app.evaluate(`${button("보관 계획 확인")}.click()`);
		await app.until(
			"document.querySelector('.retention-preview .retention-issues li')",
			30,
		);
		assert(
			await app.evaluate(
				`document.querySelector('.retention-issues').textContent.includes(${JSON.stringify(missing.title)})`,
			),
		);
		assert.equal(
			await app.evaluate(
				"document.querySelectorAll('.retention-preview .retention-items tbody tr').length",
			),
			1,
		);
		await app.evaluate(`${button("선택에서 제외")}.click()`);
		await app.until("!document.querySelector('.retention-preview')");
		await app.evaluate(`${button("보관 계획 확인")}.click()`);
		await app.until("document.querySelector('.retention-preview')");
		assert.equal(
			await app.evaluate(
				"document.querySelectorAll('.retention-issues li').length",
			),
			0,
		);
		await app.evaluate(`${button("일괄 보관 승인")}.click()`);
		await app.until(
			"document.querySelector('.retention-result')?.dataset.state==='completed'",
		);
		assert(!fs.existsSync(healthy.current_path));
		assert.equal(hash(moved), originalHash);
		assert.equal(
			db
				.prepare("SELECT applied_version FROM file_reviews WHERE file_id=?")
				.get(missing.id).applied_version,
			null,
		);
		return {
			normalBookRetained: true,
			externalBookPreserved: true,
			perBookIssueVisible: true,
			explicitExclusion: true,
		};
	} finally {
		db.close();
		await app.stop();
	}
}
async function inputValue(instance, selector, value) {
	await instance.until(`document.querySelector(${JSON.stringify(selector)})`);
	await instance.evaluate(
		`(()=>{const e=document.querySelector(${JSON.stringify(selector)});Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(e,${JSON.stringify(value)});e.dispatchEvent(new Event('input',{bubbles:true}));})()`,
	);
}
async function saveIntakePath(instance, downloadRoot) {
	await navigate(instance, "설정", "경로");
	const save = button("다운로드 경로 저장");
	const enabled = `${save}?.matches(':enabled:not([aria-disabled="true"])')`;
	await instance.until(enabled);
	await inputValue(
		instance,
		await fieldSelector(instance, "다운로드 폴더"),
		downloadRoot,
	);
	await instance.evaluate(`${save}.click()`);
	await instance.until(enabled);
}
const catalogReady =
	"document.querySelector('.library-browser[data-mode=all]')?.getAttribute('aria-busy')==='false'";
const catalogList = "document.querySelector('.catalog-card-list')";
const catalogRow = (index) =>
	`${catalogList}?.querySelector(${JSON.stringify(`button[data-index="${index}"]`)})`;
async function scrollLibrary(instance, index) {
	await instance.until(
		`${catalogReady} && ${catalogList}?.querySelector('.book-row')`,
	);
	await instance.evaluate(
		"(()=>{const list=" +
			catalogList +
			"; const card=list.querySelector('li:not(.catalog-card-spacer)'); const stride=card.getBoundingClientRect().height+12; list.scrollTop=" +
			index +
			"*stride;})()",
	);
	await instance.until(`Boolean(${catalogRow(index)})`);
}
async function openWorkManager(app, tab) {
	const opener = button("작품 관리", ".book-detail button");
	await app.until(
		"Boolean(" +
			opener +
			") && !" +
			opener +
			".matches(':disabled,[aria-disabled=true]')",
	);
	await app.evaluate(`${opener}.click()`);
	await app.until(
		"document.querySelector('.review-organization-dialog[open]')",
	);
	if (tab)
		await app.evaluate(
			`${button(tab, ".review-organization-dialog [role=tab]")}.click()`,
		);
}
async function chooseIntakeAction(instance, sourceKey, label) {
	const trigger = `Array.from(document.querySelectorAll('.intake-table tbody tr')).find(row=>row.dataset.sourceKey===${JSON.stringify(sourceKey)})?.querySelector('button[aria-haspopup="menu"]')`;
	await instance.until(
		`Boolean(${trigger}) && !${trigger}.matches(':disabled,[aria-disabled="true"]')`,
	);
	await instance.evaluate(`${trigger}.focus()`);
	for (const type of ["keyDown", "keyUp"]) {
		await instance.rpc("Input.dispatchKeyEvent", {
			type,
			key: "Enter",
			code: "Enter",
			windowsVirtualKeyCode: 13,
			text: type === "keyDown" ? "\r" : undefined,
		});
	}
	const action = `Array.from(document.querySelectorAll('[role="menuitem"]')).find(e=>e.textContent.trim()===${JSON.stringify(label)})`;
	await instance.until(`Boolean(${action})`);
	await instance.evaluate(`${action}.click()`);
}
async function recoveryFlow(directory, profile) {
	const app = await openDesktop(directory, "recovery");
	await navigate(app, "설정", "백업·복원");
	const db = new DatabaseSync(path.join(directory, "catalog.sqlite"), {
		readOnly: true,
	});
	try {
		await app.until("document.querySelector('.recovery-panel')");
		await navigate(app, "설정", "백업·복원");
		const before = db
			.prepare("SELECT catalog_id FROM catalog_meta")
			.get().catalog_id;
		const entry = db
			.prepare(
				"SELECT f.id,f.current_path FROM files f WHERE f.file_state='available' AND f.collection IN ('store','favorite','favorite-artist') AND NOT EXISTS(SELECT 1 FROM file_reviews r WHERE r.file_id=f.id) ORDER BY f.id",
			)
			.all()
			.find((f) => fs.existsSync(f.current_path));
		assert(entry);
		assert(
			path
				.relative(scratch, entry.current_path)
				.startsWith(`legacy${path.sep}`),
		);
		const originalHash = hash(entry.current_path);
		await app.evaluate(`${button("현재 카탈로그 백업 만들기")}.click()`);
		await app.until(
			"Array.from(document.querySelectorAll('.recovery-panel [role=status]')).some(e=>e.textContent.includes('백업을 만들었습니다'))",
		);
		const backup = await app.evaluate(
			"document.querySelector('input[aria-label=\"복원할 백업\"]').value",
		);
		const backupHash = hash(backup);
		const folder = path.join(scratch, "reconnected");
		fs.mkdirSync(folder);
		const target = path.join(folder, "바뀐 제목.zip");
		fs.copyFileSync(entry.current_path, target);
		fs.unlinkSync(entry.current_path);
		await app.evaluate(
			`(()=>{const e=document.querySelector('textarea[aria-label="현재 파일 폴더"]');Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(e,${JSON.stringify([path.join(profile, "books"), path.join(scratch, "review-store"), folder].join("\n"))});e.dispatchEvent(new Event('input',{bubbles:true}));})()`,
		);
		await app.evaluate(`${button("백업과 파일 대조")}.click()`);
		await app.until(
			"document.querySelector('.recovery-result')?.dataset.state==='prepared'",
		);
		await app.until(
			"document.querySelector('.recovery-panel [aria-busy]')?.getAttribute('aria-busy')==='false'",
		);
		assert.equal(
			db.prepare("SELECT current_path FROM files WHERE id=?").get(entry.id)
				.current_path,
			entry.current_path,
			"preview cannot update the catalog",
		);
		assert(
			await app.evaluate(
				`Boolean(document.querySelector('.recovery-items [data-file-id="${entry.id}"]'))`,
			),
		);
		assert.equal(
			await app.evaluate(
				`document.querySelectorAll('.recovery-items [data-file-id="${entry.id}"] .recovery-candidate').length`,
			),
			0,
		);
		await inputValue(
			app,
			`input[aria-label="직접 지정 파일 ${entry.id}"]`,
			target,
		);
		await app.evaluate(
			`document.querySelector('.recovery-items [data-file-id="${entry.id}"] button[type=submit]').click()`,
		);
		await app.until(
			`document.querySelector('.recovery-items [data-file-id="${entry.id}"] button[aria-pressed]') && document.querySelector('.recovery-panel [aria-busy]')?.getAttribute('aria-busy')==='false'`,
		);
		assert.equal(
			await app.evaluate(
				`document.querySelector('.recovery-items [data-file-id="${entry.id}"] button[aria-pressed]').getAttribute('aria-pressed')`,
			),
			"false",
		);
		await app.evaluate(
			`document.querySelector('.recovery-items [data-file-id="${entry.id}"] button[aria-pressed]').click()`,
		);
		await app.until(
			`document.querySelector('.recovery-items [data-file-id="${entry.id}"] button[aria-pressed]')?.getAttribute('aria-pressed')==='true'`,
		);
		await app.until(
			"document.querySelector('.recovery-panel [aria-busy]')?.getAttribute('aria-busy')==='false'",
		);
		assert.equal(
			db.prepare("SELECT current_path FROM files WHERE id=?").get(entry.id)
				.current_path,
			entry.current_path,
		);
		for (const width of [375, 768, 1440]) {
			await app.rpc("Emulation.setDeviceMetricsOverride", {
				width,
				height: 950,
				deviceScaleFactor: 1,
				mobile: false,
			});
			assert(
				await app.evaluate("document.documentElement.scrollWidth<=innerWidth"),
				`recovery width ${width}`,
			);
			const shot = await app.rpc("Page.captureScreenshot", { format: "png" });
			fs.writeFileSync(
				path.join(area, `recovery-${width}.png`),
				Buffer.from(shot.data, "base64"),
			);
		}
		await app.evaluate(`${button("선택한 연결로 복원 승인")}.focus()`);
		assert.equal(
			await app.evaluate("document.activeElement.textContent"),
			"선택한 연결로 복원 승인",
		);
		for (const type of ["keyDown", "keyUp"])
			await app.rpc("Input.dispatchKeyEvent", {
				type,
				key: "Enter",
				code: "Enter",
				windowsVirtualKeyCode: 13,
				text: type === "keyDown" ? "\r" : undefined,
			});
		try {
			await app.until(
				"document.querySelector('.recovery-result')?.dataset.state==='applied'",
			);
		} catch (e) {
			throw new Error(
				`${e}; recovery=${await app.evaluate("document.querySelector('.recovery-panel').innerText")}`,
			);
		}
		const after = db
			.prepare("SELECT id,current_path,file_state FROM files WHERE id=?")
			.get(entry.id);
		assert.equal(
			path.resolve(after.current_path.replace(/^\\\\\?\\/, "")),
			target,
		);
		assert.equal(after.file_state, "available");
		assert.equal(hash(after.current_path), originalHash);
		assert.equal(hash(backup), backupHash);
		await navigate(app, "장서");
		await app.until(
			"document.querySelector('.library-browser')?.getAttribute('aria-busy')==='false'",
		);
		const title = db
			.prepare(
				"SELECT w.display_title FROM files f JOIN editions e ON e.id=f.edition_id JOIN works w ON w.id=e.work_id WHERE f.id=?",
			)
			.get(entry.id).display_title;
		await inputValue(app, 'input[aria-label="장서 검색"]', title);
		await app.until(
			`Array.from(document.querySelectorAll('.book-row')).some(b=>b.value===${JSON.stringify(entry.id)})`,
		);
		await app.evaluate(
			`Array.from(document.querySelectorAll('.book-row')).find(b=>b.value===${JSON.stringify(entry.id)}).click()`,
		);
		await app.until(
			"document.querySelector('.detail-path')?.textContent.includes('바뀐 제목.zip')",
		);

		assert.equal(
			db.prepare("SELECT catalog_id FROM catalog_meta").get().catalog_id,
			before,
		);
		assert.equal(
			db
				.prepare("SELECT count(*) n FROM file_reconnections WHERE file_id=?")
				.get(entry.id).n,
			1,
		);
		const call = async (args) =>
			JSON.parse(
				(
					await execute(cli, [...args, "--data-dir", directory], {
						windowsHide: true,
					})
				).stdout,
			);

		const p = await call(["import-legacy", "preview", profile]);
		await call(["import-legacy", "apply", p.importId]);
		assert.equal(
			db.prepare("SELECT current_path FROM files WHERE id=?").get(entry.id)
				.current_path,
			after.current_path,
			"legacy reimport must preserve manual reconnection",
		);
		return {
			backupPreserved: true,
			manualCandidateConfirmed: true,
			renamedCopyManuallyProposed: true,
			previewUnchanged: true,
			keyboardApproval: true,
			reimportPreserved: true,
			fileId: entry.id,
			path: after.current_path,
		};
	} finally {
		db.close();
		await app.stop();
	}
}
async function realRecoveryCopyFlow() {
	const directory = path.join(scratch, "real-catalog-copy");
	fs.mkdirSync(directory);
	const source = path.join(
		process.env.LOCALAPPDATA,
		"io.github.rlatmfrl24.rosemary.next/catalog.sqlite",
	);
	const python =
		'import sqlite3,sys,pathlib; a=sqlite3.connect(pathlib.Path(sys.argv[1]).as_uri()+"?mode=ro",uri=True); b=sqlite3.connect(sys.argv[2]); a.backup(b); b.close(); a.close()';
	execFileSync(
		"python",
		["-c", python, source, path.join(directory, "catalog.sqlite")],
		{ windowsHide: true },
	);
	const db = new DatabaseSync(source, { readOnly: true });
	const rows = db
		.prepare(
			"SELECT id,current_path,native_stamp,file_state FROM files ORDER BY id",
		)
		.all();
	const catalogId = db
		.prepare("SELECT catalog_id FROM catalog_meta")
		.get().catalog_id;
	db.close();
	const app = await openDesktop(directory, "real-recovery-copy");
	await navigate(app, "설정", "백업·복원");
	try {
		await app.until("document.querySelector('.recovery-panel')");
		await navigate(app, "설정", "백업·복원");
		await app.until(
			"document.querySelector('textarea[aria-label=\"현재 파일 폴더\"]')?.value.includes('D:')",
		);
		await app.evaluate(`${button("현재 카탈로그 백업 만들기")}.click()`);
		await app.until(
			"document.querySelector('.recovery-panel [aria-busy]')?.getAttribute('aria-busy')==='false' && document.querySelector('input[aria-label=\"복원할 백업\"]')?.value.length>0",
			600,
		);
		const started = performance.now();
		await app.evaluate(`${button("백업과 파일 대조")}.click()`);
		await app.until(
			"document.querySelector('.recovery-result')?.dataset.state==='prepared' && document.querySelector('.recovery-panel [aria-busy]')?.getAttribute('aria-busy')==='false'",
			3600,
		);
		const previewMs = performance.now() - started;
		const state = new DatabaseSync(path.join(directory, "catalog.sqlite"), {
			readOnly: true,
		});
		assert.equal(
			state.prepare("SELECT catalog_id FROM catalog_meta").get().catalog_id,
			catalogId,
		);
		assert.equal(
			state.prepare("SELECT count(*) n FROM files").get().n,
			rows.length,
		);
		state.close();
		const startedApply = performance.now();
		await app.evaluate(`${button("선택한 연결로 복원 승인")}.click()`);
		await app.until(
			"document.querySelector('.recovery-result')?.dataset.state==='applied' || document.querySelector('.recovery-panel [role=alert]')",
			18000,
		);
		assert.equal(
			await app.evaluate(
				"document.querySelector('.recovery-panel [role=alert]')?.textContent??''",
			),
			"",
		);
		const applyMs = performance.now() - startedApply;
		const after = new DatabaseSync(path.join(directory, "catalog.sqlite"), {
			readOnly: true,
		});
		const values = after
			.prepare(
				"SELECT id,current_path,native_stamp,file_state FROM files ORDER BY id",
			)
			.all();
		assert.equal(values.length, rows.length);
		const normalize = (v) => v.replace(/^\\\\\?\\/, "").toLowerCase();
		for (let n = 0; n < rows.length; n++) {
			assert.equal(values[n].id, rows[n].id);
			assert.equal(
				normalize(values[n].current_path),
				normalize(rows[n].current_path),
			);
			assert.equal(values[n].native_stamp, rows[n].native_stamp);
			assert.equal(values[n].file_state, rows[n].file_state);
		}
		assert.equal(
			after.prepare("PRAGMA integrity_check").get().integrity_check,
			"ok",
		);
		after.close();
		return {
			scope:
				"Live catalog backup copy only; real archive paths read, no archive mutations or live catalog restore",
			files: rows.length,
			previewMs: Math.round(previewMs),
			applyMs: Math.round(applyMs),
			idPathIdentityPreserved: true,
		};
	} finally {
		await app.stop();
	}
}
async function libraryFlow(directory, profile, real = false) {
	let report;
	if (!real) {
		const call = async (args) =>
			JSON.parse(
				(
					await execute(cli, [...args, "--data-dir", directory], {
						windowsHide: true,
					})
				).stdout,
			);
		const preview = await call(["import-legacy", "preview", profile]);
		report = await call(["import-legacy", "apply", preview.importId]);
	}
	const started = performance.now();
	const instance = await openDesktop(
		directory,
		real ? "real-library" : "library",
	);
	await navigate(instance, "장서");
	try {
		await instance.until(
			"document.querySelector('.library-browser')?.getAttribute('aria-busy')==='false'",
		);
		const listVisibleMs = Math.round(performance.now() - started);
		const status = await cliStatus(directory);
		const db = new DatabaseSync(path.join(directory, "catalog.sqlite"), {
			readOnly: true,
		});
		const counts = db
			.prepare(
				"SELECT collection AS role,count(*) AS n FROM files WHERE collection IN ('store','favorite','favorite-artist') GROUP BY collection",
			)
			.all();
		const expectedStored = counts.reduce((sum, { n }) => sum + n, 0);
		if (!real) {
			const source = new DatabaseSync(path.join(profile, "crawler.sqlite"), {
				readOnly: true,
			});
			try {
				assert.equal(
					status.files,
					source
						.prepare(
							"SELECT count(*) AS n FROM managed_library_files WHERE moved_to IS NULL AND removed_at IS NULL",
						)
						.get().n,
				);
			} finally {
				source.close();
			}
		}
		assert(
			await instance.evaluate(
				"Boolean(document.querySelector('.library-browser .review-card'))",
			),
			"The library has reached the shared book card list",
		);
		assert.equal(
			await instance.evaluate(
				"Number(document.querySelector('.library-browser').dataset.total)",
			),
			expectedStored,
		);
		assert.equal(
			db.prepare("PRAGMA integrity_check").get().integrity_check,
			"ok",
		);
		assert.equal(db.prepare("PRAGMA foreign_key_check").all().length, 0);
		const details = {
			real,
			files: status.files,
			stored: expectedStored,
			catalogId: status.catalogId,
			listVisibleMs,
			report,
		};
		const collectionLabels = {
			store: "일반 보관",
			favorite: "특별 보관",
			"favorite-artist": "작가 보관",
		};
		for (const { role, n } of counts) {
			await chooseOption(
				instance,
				"#library-collection-filter",
				collectionLabels[role],
			);
			await instance.until(
				`document.querySelector('.library-browser')?.getAttribute('aria-busy')==='false' && Number(document.querySelector('.library-browser').dataset.total)===${n}`,
			);
		}
		await chooseOption(instance, "#library-collection-filter", "전체 장서");
		await instance.until(
			`document.querySelector('.library-browser')?.getAttribute('aria-busy')==='false' && Number(document.querySelector('.library-browser').dataset.total)===${expectedStored}`,
		);
		assert.equal(
			await instance.evaluate(
				"document.querySelector('.library-browser').dataset.loaded",
			),
			String(Math.min(expectedStored, 50)),
		);
		assert(
			await instance.evaluate(
				"document.querySelectorAll('.catalog-card-list .book-row').length < 20",
			),
		);
		if (expectedStored > 50) {
			await scrollLibrary(instance, 50);
			assert(
				Number(
					await instance.evaluate(
						"document.querySelector('.library-browser').dataset.loaded",
					),
				) > 50,
			);
		}
		await scrollLibrary(instance, 0);
		const newTerm = "__rosemary_absent_7b512a__";
		await instance.evaluate(
			`document.querySelector('input[aria-label="장서 검색"]').dispatchEvent(new CompositionEvent('compositionstart',{bubbles:true}))`,
		);
		await inputValue(instance, 'input[aria-label="장서 검색"]', newTerm);
		await delay(350);
		assert(
			(await instance.evaluate(
				"Number(document.querySelector('.library-browser').dataset.total)",
			)) === expectedStored,
			"IME must defer query",
		);
		await instance.evaluate(
			`document.querySelector('input[aria-label="장서 검색"]').dispatchEvent(new CompositionEvent('compositionend',{bubbles:true}))`,
		);
		await instance.until(
			"document.querySelector('.library-browser')?.getAttribute('aria-busy')==='false' && document.querySelector('.no-results')",
		);
		await delay(300);
		assert.equal(
			await instance.evaluate(
				"Number(document.querySelector('.library-browser').dataset.total)",
			),
			0,
		);
		details.imeDefersSearch = true;
		await inputValue(instance, 'input[aria-label="장서 검색"]', "");
		await instance.until(
			`document.querySelector('.library-browser')?.getAttribute('aria-busy')==='false' && Number(document.querySelector('.library-browser').dataset.total)===${expectedStored}`,
		);
		details.viewportChecks = [];
		for (const width of [375, 768, 1440]) {
			await instance.rpc("Emulation.setDeviceMetricsOverride", {
				width,
				height: 900,
				deviceScaleFactor: 1,
				mobile: false,
			});
			const layout = await instance.evaluate(
				"({width:innerWidth,scrollWidth:document.documentElement.scrollWidth})",
			);
			assert(layout.scrollWidth <= width);
			details.viewportChecks.push(layout);
		}
		if (real && !process.argv.includes("--skip-viewer")) {
			const candidate = db
				.prepare(
					"SELECT f.id FROM files f WHERE file_state='available' AND collection IN ('store','favorite','favorite-artist') ORDER BY f.id LIMIT 1",
				)
				.get();
			assert(candidate, "Real existing archive must be reachable");
			// Query through the UI, then use its normal selection and open control.
			const title = db
				.prepare(
					"SELECT coalesce(w.manual_title,w.display_title) AS title FROM files f JOIN editions e ON e.id=f.edition_id JOIN works w ON w.id=e.work_id WHERE f.id=?",
				)
				.get(candidate.id).title;
			await inputValue(
				instance,
				'input[aria-label="장서 검색"]',
				title.slice(0, 80),
			);
			await instance.until(
				`document.querySelector('.library-browser')?.getAttribute('aria-busy')==='false' && Array.from(document.querySelectorAll('.book-row')).some(b=>b.value===${JSON.stringify(candidate.id)})`,
			);
			await instance.evaluate(
				`Array.from(document.querySelectorAll('.book-row')).find(b=>b.value===${JSON.stringify(candidate.id)}).click()`,
			);
			await instance.until("document.querySelector('.book-detail h2')");
			const archive = db
				.prepare("SELECT current_path FROM files WHERE id=?")
				.get(candidate.id).current_path;
			const originalHash = hash(archive);
			await instance.evaluate(`${button("반디뷰로 열기")}.click()`);
			await instance.until(
				"Array.from(document.querySelectorAll('[role=status]')).some(e=>e.textContent.includes('반디뷰에 열기'))",
			);
			assert.equal(hash(archive), originalHash);
			details.viewerRequested = true;
			details.openedFileId = candidate.id;
			details.openedArchive = archive;
			details.openedArchiveSha256 = originalHash;
			if (process.argv.includes("--observe-viewer")) {
				fs.writeFileSync(
					path.join(area, "viewer-checkpoint.json"),
					JSON.stringify({ archive, fileId: candidate.id }),
				);
				for (
					let attempt = 0;
					attempt < 360 && !fs.existsSync(path.join(area, "viewer-observed"));
					attempt++
				)
					await delay(500);
				assert(
					fs.existsSync(path.join(area, "viewer-observed")),
					"Actual viewer observation required",
				);
			}
		}
		if (!real) {
			const screenshot = await instance.rpc("Page.captureScreenshot", {
				format: "png",
			});
			fs.writeFileSync(
				path.join(area, "library.png"),
				Buffer.from(screenshot.data, "base64"),
			);
		}
		db.close();
		return details;
	} finally {
		await instance.stop();
	}
}

async function completedEngineFlow(directory) {
	const sourceKey = "e-hentai:4333399:974df66360";
	const tasksBefore = (
		await (await fetch("http://127.0.0.1:16009/list")).json()
	).list;
	const task = tasksBefore.find((t) =>
		t.url?.includes("/g/4333399/974df66360"),
	);
	assert(task?.done && task.name_zip);
	const db = new DatabaseSync(path.join(directory, "catalog.sqlite"), {
		readOnly: true,
	});
	const settings = JSON.parse(
		db.prepare("SELECT value FROM app_settings WHERE key='intake'").get().value,
	);
	const archive = path.resolve(settings.downloaderDir, task.name_zip);
	const archiveBefore = hash(archive);
	const pendingBefore = db
		.prepare("SELECT count(*) AS n FROM intake_items WHERE state='pending'")
		.get().n;
	const before = db
		.prepare("SELECT state FROM intake_items WHERE source_key=?")
		.get(sourceKey);
	assert.equal(before.state, "pending");
	let instance = await openDesktop(directory, "intake-completed-engine");
	try {
		await instance.until(
			"Array.from(document.querySelectorAll('a')).some(a=>a.href.includes('/g/4333399/974df66360/'))",
		);
		await navigate(instance, "설정", "수집 조건");
		await instance.until(
			"document.querySelector('.settings-page fieldset')?.disabled===false",
		);
		await navigate(instance, "수집·다운로드");
		await chooseIntakeAction(instance, sourceKey, "전송");
		await instance.until("document.body.textContent.includes('검토 등록 1건')");
		await navigate(instance, "신작 검토");
		await instance.until(
			"document.querySelector('.review-screening')?.dataset.total==='1'",
		);
		const linked = db
			.prepare("SELECT state,file_id FROM intake_items WHERE source_key=?")
			.get(sourceKey);
		assert.equal(linked.state, "ready");
		const file = db
			.prepare(
				"SELECT current_path,sha256,collection,file_state,native_stamp FROM files WHERE id=?",
			)
			.get(linked.file_id);
		assert.equal(file.sha256, archiveBefore);
		assert.equal(hash(archive), archiveBefore);
		assert.equal(file.collection, "new");
		assert.equal(file.file_state, "available");
		assert(file.native_stamp);
		assert.equal(
			db.prepare("SELECT count(*) AS n FROM file_reviews").get().n,
			0,
		);
		const others = db
			.prepare(
				"SELECT count(*) AS n FROM intake_items WHERE source_key<>? AND state='pending'",
			)
			.get(sourceKey).n;
		assert.equal(others, pendingBefore - 1);
		const after = (await (await fetch("http://127.0.0.1:16009/list")).json())
			.list;
		assert.equal(after.length, tasksBefore.length);
		assert.equal(
			after.find((t) => t.url?.includes("/g/4333399/974df66360")).uid,
			task.uid,
		);
		await instance.stop();
		instance = await openDesktop(directory, "intake-completed-engine-restart");
		await navigate(instance, "신작 검토");
		await instance.until(
			"document.querySelector('.review-screening')?.dataset.total==='1'",
		);
		const cliItem = JSON.parse(
			(
				await execute(cli, ["show", linked.file_id, "--data-dir", directory], {
					windowsHide: true,
				})
			).stdout,
		);
		assert.equal(cliItem.collection, "new");
		assert.equal(cliItem.reviewDecision, "unreviewed");
		return {
			actualSource: true,
			actualEngine: true,
			actualArchive: true,
			sourceKey,
			fileId: linked.file_id,
			pages: 39,
			unchangedArchiveSha256: archiveBefore,
			externalTaskCount: after.length,
			externalUid: task.uid,
			otherItemsNotSent: others,
			restartRetained: true,
		};
	} finally {
		db.close();
		await instance.stop();
	}
}

async function liveIntakeFlow(sourceData) {
	const directory = path.join(scratch, "intake-live");
	fs.mkdirSync(directory);
	const backup = JSON.parse(
		(
			await execute(cli, ["backup", "--data-dir", sourceData], {
				windowsHide: true,
			})
		).stdout,
	);
	fs.copyFileSync(backup.path, path.join(directory, "catalog.sqlite"));
	const db = new DatabaseSync(path.join(directory, "catalog.sqlite"));
	const settings = JSON.parse(
		db.prepare("SELECT value FROM app_settings WHERE key='intake'").get().value,
	);
	settings.excluded = [
		...new Set([
			...settings.excluded,
			...db
				.prepare("SELECT metadata_json FROM intake_items")
				.all()
				.flatMap((r) =>
					JSON.parse(r.metadata_json).tags.map((t) =>
						t.includes(":") ? t : `other:${t}`,
					),
				),
		]),
	];
	settings.autoStart = false;
	const config = path.join(scratch, "live-intake-settings.json");
	fs.writeFileSync(config, JSON.stringify(settings));
	const configured = JSON.parse(
		(
			await execute(
				cli,
				["intake", "configure", config, "--data-dir", directory],
				{ windowsHide: true },
			)
		).stdout,
	);
	assert.equal(
		configured.pending,
		0,
		"live crawl observation must not send any existing pending items",
	);
	const before = await cliStatus(directory);
	const started = JSON.parse(
		(
			await execute(cli, ["intake", "start", "--data-dir", directory], {
				windowsHide: true,
			})
		).stdout,
	);
	db.prepare(
		"UPDATE intake_runs SET state='blocked',error='temporary metadata failure' WHERE id=?",
	).run(started.run.id);
	const instance = await openDesktop(directory, "intake-live");
	try {
		await instance.until(
			`${button("이어서")}?.matches(':enabled:not([aria-disabled=true])')`,
		);
		await instance.evaluate(
			`${button("이어서")}.click();setTimeout(()=>${button("중단")}?.click(),500)`,
		);
		await instance.until(
			`${button("수집 시작")}?.matches(':enabled:not([aria-disabled=true])')`,
		);
		const run = db
			.prepare(
				"SELECT id,state,pages,error FROM intake_runs ORDER BY rowid DESC LIMIT 1",
			)
			.get();
		assert.equal(run.state, "complete");
		assert.equal(
			run.id,
			started.run.id,
			"normal UI must retry the saved blocked run",
		);
		assert.equal(run.pages, 1);
		assert.equal((await cliStatus(directory)).files, before.files);
		assert(
			!fs.existsSync(path.join(directory, "intake-dispatch.sqlite")),
			"observation must never create a submission claim",
		);
		return {
			actualSource: true,
			uiStartStop: true,
			resumedBlockedRun: true,
			pages: run.pages,
			exactCursorReached: true,
			items: db.prepare("SELECT count(*) AS n FROM intake_items").get().n,
			noSubmission: true,
		};
	} finally {
		db.close();
		await instance.stop();
	}
}

async function intakeFlow(directory, profile) {
	const incoming = path.join(scratch, "intake-incoming");
	fs.mkdirSync(incoming);
	const archive = path.join(incoming, "[N／A][N／A] 완료 신작.zip");
	const fixtureArchive = path.join(
		profile,
		"books",
		fs.readdirSync(path.join(profile, "books")).find((n) => n.endsWith(".zip")),
	);
	await execute(
		"python",
		[
			"-c",
			`import sys
from base64 import b64decode
from zipfile import ZipFile
with ZipFile(sys.argv[1], 'w') as book:
    book.writestr('page001.png', b64decode('iVBORw0KGgoAAAANSUhEUgAAAAMAAAABCAIAAACUgoPjAAAAC0lEQVR4nGNggAEAAAoAAX+AdF4AAAAASUVORK5CYII='))`,
			archive,
		],
		{ windowsHide: true },
	);
	const before = await cliStatus(directory);
	const db = new DatabaseSync(path.join(directory, "catalog.sqlite"));
	db.exec(
		"INSERT INTO intake_runs(id,stop_url,state) VALUES('ui-intake','https://e-hentai.org/g/100/aaaaaaaaaa/','complete')",
	);
	const metadata = {
		gid: 9000000001,
		token: "aaaaaaaaaa",
		title: "[Oreco] 신작 연결 검증",
		filecount: "1",
		tags: ["language:korean"],
	};
	db.prepare(
		"INSERT INTO intake_items(source_key,gid,token,url,title,metadata_json,run_id,state) VALUES(?,?,?,?,?,?,?,'unknown')",
	).run(
		"e-hentai:9000000001:aaaaaaaaaa",
		"9000000001",
		"aaaaaaaaaa",
		"https://e-hentai.org/g/9000000001/aaaaaaaaaa/",
		metadata.title,
		JSON.stringify(metadata),
		"ui-intake",
	);
	let instance = await openDesktop(directory, "intake-connection");
	try {
		await instance.until("document.querySelector('.intake-panel')");
		await saveIntakePath(instance, incoming);
		await navigate(instance, "설정", "수집 조건");
		await instance.until(
			"document.querySelector('.settings-page fieldset')?.disabled===false",
		);
		await inputValue(
			instance,
			await fieldSelector(instance, "마지막 수집 작품 URL"),
			"https://e-hentai.org/g/100/aaaaaaaaaa/",
		);
		await instance.evaluate(`${button("수집 조건 저장")}.click()`);
		await instance.until(
			`!${button("수집 조건 저장")}.matches(':disabled,[aria-disabled="true"]')`,
		);
		await navigate(instance, "수집·다운로드");
		assert(
			await instance.evaluate(
				`${button("대기작 0건 전송")}.matches(':disabled,[aria-disabled="true"]')`,
			),
			"empty queue disables bulk dispatch after configuration",
		);
		await chooseIntakeAction(
			instance,
			"e-hentai:9000000001:aaaaaaaaaa",
			"파일 연결",
		);
		await instance.until(`Boolean(${button("확인·등록")})`);
		await inputValue(instance, "dialog[open] input", fixtureArchive);
		await instance.evaluate(`${button("확인·등록")}.click()`);
		await instance.until(
			`document.body.textContent.includes('파일이 등록된 관리 범위를 벗어났습니다.') && !${button("확인·등록")}.matches(':disabled,[aria-disabled="true"]')`,
		);
		assert.equal((await cliStatus(directory)).files, before.files);
		await instance.evaluate(`${button("취소", "dialog[open] button")}.click()`);
		await instance.until("!document.querySelector('dialog[open]')");
		db.prepare(
			"UPDATE intake_items SET state='output_needed',engine_json=? WHERE gid=?",
		).run(
			JSON.stringify({
				url: "https://e-hentai.org/g/9000000001/aaaaaaaaaa/",
				done: true,
				name_zip: archive,
			}),
			"9000000001",
		);
		await instance.evaluate(`${button("완료 파일 대조")}.click()`);
		await instance.until("document.body.textContent.includes('검토 등록 1건')");
		assert.equal(
			await instance.evaluate(
				"document.querySelectorAll('.intake-table tr[data-state=ready]').length",
			),
			1,
			"검토에 등록한 작품도 다운로드 완료로 남습니다.",
		);
		assert(
			await instance.evaluate(
				"document.querySelector('.intake-pagination')?.textContent.includes('1–1 / 1건')",
			),
		);
		const linked = db
			.prepare(
				"SELECT file_id,state FROM intake_items WHERE source_key='e-hentai:9000000001:aaaaaaaaaa'",
			)
			.get();
		assert.equal(linked.state, "ready");
		assert(linked.file_id);
		assert.equal(
			db
				.prepare("SELECT count(*) n FROM intake_dismissals WHERE source_key=?")
				.get("e-hentai:9000000001:aaaaaaaaaa").n,
			0,
		);
		await navigate(instance, "신작 검토");
		const linkedRow = `Array.from(document.querySelectorAll('.review-screening .book-row')).find(row=>row.value===${JSON.stringify(linked.file_id)})`;
		await instance.until(`Boolean(${linkedRow})`);
		await instance.evaluate(
			`${linkedRow}.closest('li').querySelector('.screening-details').click()`,
		);
		await instance.until(
			"document.querySelector('.reading-book-detail .review-artist-list')?.textContent.includes('Oreco')",
		);
		assert.deepEqual(
			db
				.prepare(
					"SELECT name FROM edition_artists WHERE edition_id=(SELECT edition_id FROM files WHERE id=?) ORDER BY name",
				)
				.all(linked.file_id)
				.map((row) => row.name),
			["Oreco"],
		);
		assert.equal((await cliStatus(directory)).files, before.files + 1);
		const readback = db
			.prepare(
				"SELECT collection,file_state,native_stamp,sha256 FROM files WHERE id=?",
			)
			.get(linked.file_id);
		assert.equal(readback.collection, "new");
		assert.equal(readback.file_state, "available");
		assert.equal(readback.sha256, hash(archive));
		assert(readback.native_stamp);
		assert.equal(
			db
				.prepare("SELECT count(*) AS n FROM file_reviews WHERE file_id=?")
				.get(linked.file_id).n,
			0,
		);
		for (const width of [375, 768, 1440]) {
			await instance.rpc("Emulation.setDeviceMetricsOverride", {
				width,
				height: 900,
				deviceScaleFactor: 1,
				mobile: false,
			});
			assert(
				await instance.evaluate(
					"document.documentElement.scrollWidth<=innerWidth+1",
				),
			);
		}
		await instance.stop();
		instance = await openDesktop(directory, "intake-restart");
		await instance.until("document.body.textContent.includes('검토 등록 1건')");
		assert.equal(
			await instance.evaluate(
				"document.querySelectorAll('.intake-table tr[data-source-key]').length",
			),
			1,
		);
		await navigate(instance, "신작 검토");
		await instance.until(
			`document.querySelector('.review-screening[aria-busy="false"]') && ${linkedRow}`,
		);
		await instance.evaluate(`${linkedRow}.focus()`);
		await pressKey(instance, "Delete", 46);
		const reload = button("다시 불러오기", ".review-screening header button");
		const onlyHidden = `!(${linkedRow}) && document.querySelector('.review-totals')?.textContent.includes('숨김 1편')`;
		await instance.until(`${onlyHidden} && document.activeElement===${reload}`);
		const reviewFolder = path.join(incoming, "new");
		fs.writeFileSync(
			reviewFolder,
			"A file blocks access to the new archive folder",
		);
		await pressKey(instance, "Enter", 13);
		await instance.until(
			`${onlyHidden} && document.querySelector('.review-screening[aria-busy=false] [role=alert]')?.textContent.includes('신규 폴더를 확인하지 못했습니다')`,
		);
		fs.unlinkSync(reviewFolder);
		fs.mkdirSync(reviewFolder);
		const lateBook = path.join(reviewFolder, "[검증 작가] 목록 새 작품.zip");
		const pages = fs.readFileSync(fixtureArchive);
		const comment = Buffer.from("screening reload fixture");
		assert.equal(pages.readUInt32LE(pages.length - 22), 0x06054b50);
		pages.writeUInt16LE(comment.length, pages.length - 2);
		fs.writeFileSync(lateBook, Buffer.concat([pages, comment]));
		await instance.evaluate(`${reload}.click()`);
		await instance.until(
			`Boolean(${linkedRow}) && document.querySelectorAll('.screening-work').length===2 && !document.querySelector('.review-screening [role=alert]')`,
		);
		assert(
			db
				.prepare("SELECT current_path FROM files WHERE collection='new'")
				.all()
				.some(
					({ current_path }) =>
						displayPathForCheck(current_path) === displayPathForCheck(lateBook),
				),
		);
		await instance.evaluate(`${linkedRow}.focus()`);
		await pressKey(instance, "Delete", 46);
		await instance.until(onlyHidden);
		await navigate(instance, "수집·다운로드");
		await instance.until(
			"document.querySelector('.intake-table tr[data-state=ready]')?.textContent.includes('다운로드 완료')",
		);
		await navigate(instance, "신작 검토");
		await instance.until(onlyHidden);
		await instance.stop();
		instance = await openDesktop(directory, "intake-after-exclusion");
		await navigate(instance, "신작 검토");
		await instance.until(
			`Boolean(${linkedRow}) && document.querySelectorAll('.screening-work').length===2`,
		);
		assert.equal(hash(archive), readback.sha256);
		assert.equal(
			db
				.prepare("SELECT state FROM intake_items WHERE file_id=?")
				.get(linked.file_id).state,
			"ready",
		);
		assert.equal(
			db
				.prepare("SELECT count(*) n FROM new_archive_deletions WHERE file_id=?")
				.get(linked.file_id).n,
			0,
		);
		return {
			fixtureOnly: true,
			registered: 1,
			excludedWithoutDeleting: true,
			reloadedAfterFolderError: true,
			artistFilledAutomatically: true,
			completedDownloadVisible: true,
			unreviewed: true,
			rootEscapeRejected: true,
			restartRetained: true,
			fileId: linked.file_id,
		};
	} finally {
		db.close();
		await instance.stop();
	}
}

async function downloadSoundFlow() {
	const directory = path.join(scratch, "download-sound");
	await cliStatus(directory);
	const downloads = path.join(directory, "downloads");
	fs.mkdirSync(downloads);
	const archive = path.join(downloads, "완료 알림 신작.zip");
	const fixture = fixtureProfile("download-sound-archive");
	const db = new DatabaseSync(path.join(directory, "catalog.sqlite"));
	const cursorUrl = "https://e-hentai.org/g/100/aaaaaaaaaa/";
	const url = "https://e-hentai.org/g/9000070010/aaaaaaaaaa/";
	db.prepare("INSERT INTO app_settings VALUES('intake',?)").run(
		JSON.stringify({
			cursorUrl,
			downloadRoot: downloads,
			downloaderDir: "",
			preferred: [],
			excluded: [],
			autoStart: false,
		}),
	);
	db.prepare(
		"INSERT INTO intake_runs(id,stop_url,state) VALUES('sound-check',?,'complete')",
	).run(cursorUrl);
	db.prepare(
		`INSERT INTO intake_items(source_key,gid,token,url,title,metadata_json,run_id,state,engine_json)
		 VALUES('sound-check','9000070010','aaaaaaaaaa',?,'완료 알림 신작','{"filecount":"1"}','sound-check','output_needed',?)`,
	).run(url, JSON.stringify({ url, done: true, name_zip: archive }));
	const preference = db.prepare(
		"SELECT value FROM app_settings WHERE key='download_completion_sound'",
	);
	const soundOptions = db.prepare(
		"SELECT value FROM app_settings WHERE key='download_completion_sound_options'",
	);
	const completed = db.prepare(
		"SELECT state,file_id FROM intake_items WHERE source_key='sound-check'",
	);
	const toggle =
		"Array.from(document.querySelectorAll('label')).find(label=>label.textContent.trim()==='다운로드 완료 알림음')?.control";
	const editable = `${toggle}?.matches('[role=switch]:not([aria-disabled=true]):not([aria-busy=true])')`;
	const volume =
		"document.querySelector('.download-sound-fields [role=slider]')";
	const selectedSound = 'document.querySelector("#download-sound-select")';
	const volumeReady = (value) =>
		`${volume}?.getAttribute('aria-valuenow')==='${value}' && !${volume}.matches('[aria-disabled=true]')`;
	let app = await openDesktop(directory, "download-sound");
	try {
		await navigate(app, "설정", "알림");
		await app.until(
			`${editable} && ${toggle}.checked && Boolean(${button("알림음 미리 듣기")})`,
		);
		await app.evaluate(`${toggle}.click()`);
		await app.until(`${editable} && !${toggle}.checked`);
		assert.equal(preference.get().value, "0");
		await app.until(
			`${selectedSound}?.textContent.includes('Windows 기본음') && ${volumeReady(100)}`,
		);
		await chooseOption(app, "#download-sound-select", "두 음 차임");
		await app.until(
			`${selectedSound}?.textContent.includes('두 음 차임') && ${volumeReady(100)}`,
		);
		await app.evaluate(`${volume}.focus()`);
		await pressKey(app, "PageDown", 34);
		await app.until(volumeReady(90));
		assert.deepEqual(JSON.parse(soundOptions.get().value), {
			sound: "chime",
			volume: 90,
		});
		await app.stop();
		app = await openDesktop(directory, "download-sound-restart");
		await navigate(app, "설정", "알림");
		await app.until(`${editable} && !${toggle}.checked`);
		await app.until(
			`${selectedSound}?.textContent.includes('두 음 차임') && ${volumeReady(90)}`,
		);
		const original = path.join(fixture, "books", "1.zip");
		assert.equal(completed.get().state, "output_needed");
		fs.copyFileSync(original, archive);
		for (
			let attempt = 0;
			attempt < 200 && completed.get().state !== "ready";
			attempt++
		)
			await delay(100);
		const registered = completed.get();
		assert.equal(
			registered.state,
			"ready",
			"Downloads are checked on the settings page",
		);
		assert.equal(hash(archive), hash(original));
		assert.equal(
			await app.evaluate(
				"document.querySelector('.workspace-header h1')?.textContent",
			),
			"설정",
		);
		await navigate(app, "신작 검토");
		await app.until(
			`Array.from(document.querySelectorAll('.book-row')).some(row=>row.value===${JSON.stringify(registered.file_id)})`,
		);
		return {
			defaultEnabled: true,
			muteSurvivesRestart: true,
			soundAndVolumeSurviveRestart: true,
			registeredOutsideIntake: true,
		};
	} finally {
		db.close();
		await app.stop();
	}
}

async function intakeWorkspaceFlow() {
	const directory = path.join(scratch, "intake-workspace");
	await cliStatus(directory);
	const db = new DatabaseSync(path.join(directory, "catalog.sqlite"));
	db.exec(
		"INSERT INTO intake_runs(id,stop_url,state) VALUES('scroll-check','https://e-hentai.org/g/100/aaaaaaaaaa/','complete')",
	);
	const add = db.prepare(
		"INSERT INTO intake_items(source_key,gid,token,url,title,metadata_json,run_id,priority) VALUES(?,?,?,?,?,'{}','scroll-check',?)",
	);
	for (let i = 0; i < 52; i++) {
		const gid = String(9000010000 + i);
		add.run(
			`e-hentai:${gid}:aaaaaaaaaa`,
			gid,
			"aaaaaaaaaa",
			`https://e-hentai.org/g/${gid}/aaaaaaaaaa/`,
			`목록 검증 작품 ${i}`,
			i,
		);
	}
	db.exec(
		"INSERT INTO works(id,display_title) VALUES('queue-archive','검토 등록 표본');" +
			"INSERT INTO editions(id,work_id) VALUES('queue-archive','queue-archive');" +
			"INSERT INTO files(id,edition_id,current_path,path_key) VALUES('queue-archive','queue-archive','archive.zip','archive.zip');",
	);
	const complete = db.prepare(
		"UPDATE intake_items SET state='ready',file_id='queue-archive' WHERE source_key=?",
	);
	complete.run("e-hentai:9000010051:aaaaaaaaaa");
	db.exec(
		"UPDATE intake_items SET state='excluded', reason='other:exclude' WHERE gid='9000010050'",
	);
	db.exec(
		"INSERT INTO intake_runs(id,stop_url,state) VALUES('empty-check','https://e-hentai.org/g/100/aaaaaaaaaa/','complete')",
	);
	db.exec(
		"UPDATE intake_items SET state='downloading' WHERE gid IN ('9000010000','9000010001')",
	);
	let app = await openDesktop(directory, "intake-workspace");
	try {
		await app.until(
			"document.querySelectorAll('.intake-table tbody tr[data-source-key]').length===50",
		);
		assert(
			await app.evaluate(
				"document.querySelector('.intake-table [data-state=ready]')?.textContent.includes('다운로드 완료') && document.querySelector('.intake-pagination')?.textContent.includes('1–50 / 51건')",
			),
			"신규 0건으로 끝난 뒤에도 최신 발견 회차의 완료 기록이 남습니다.",
		);
		assert.deepEqual(
			await app.evaluate(
				"Array.from(document.querySelectorAll('.intake-table tbody tr')).slice(0, 3).map(row => [row.dataset.sourceKey, row.dataset.state])",
			),
			[
				["e-hentai:9000010001:aaaaaaaaaa", "downloading"],
				["e-hentai:9000010000:aaaaaaaaaa", "downloading"],
				["e-hentai:9000010051:aaaaaaaaaa", "ready"],
			],
			"두 번째 페이지에 있던 다운로드도 첫 페이지의 대기·완료 작품보다 먼저 표시합니다.",
		);
		db.exec(
			"UPDATE intake_items SET state='pending' WHERE state='downloading'",
		);
		await app.evaluate(`${button("제외 1건")}.click()`);
		await app.until(
			"document.querySelector('.intake-table [data-state=excluded]')?.textContent.includes('other:exclude') && !document.querySelector('.intake-table [data-state=ready]')",
		);
		await app.evaluate(`${button("기존 기록")}.click()`);
		await app.until(
			"document.querySelector('.intake-pagination').textContent.includes('0 / 0건')",
		);
		await app.evaluate(`${button("신규 수집")}.click()`);
		await app.until(
			"Boolean(document.querySelector('.intake-table [data-state=excluded]'))",
		);
		await app.evaluate(`${button("다운로드 51건")}.click()`);
		await app.until(
			"document.querySelectorAll('.intake-table tbody tr[data-source-key]').length===50",
		);
		for (const width of [375, 768, 1440]) {
			await app.rpc("Emulation.setDeviceMetricsOverride", {
				width,
				height: 600,
				deviceScaleFactor: 1,
				mobile: false,
			});
			await app.until(
				`innerWidth===${width} && Boolean(document.querySelector('.workspace-sidebar:not(dialog)'))===${width >= 768}`,
			);
			assert(
				await app.evaluate(`(() => {
					const control = ${button("수집 시작", ".intake-toolbar button")};
					const text = document.createTreeWalker(control, NodeFilter.SHOW_TEXT).nextNode();
					if (text?.textContent !== '수집 시작') return false;
					const range = document.createRange();
					range.selectNodeContents(text);
					const lines = range.getClientRects();
					if (lines.length !== 1) return false;
					for (let label = text.parentElement; control.contains(label); label = label.parentElement) {
						const box = label.getBoundingClientRect();
						if (lines[0].left < box.left - 0.5 || lines[0].right > box.right + 0.5) return false;
					}
					return true;
				})()`),
				`full start label at ${width}px`,
			);
			assert(
				await app.evaluate(`(() => {
				const page = document.querySelector('.workspace-content');
				const table = document.querySelector('.intake-table-scroll');
					const toolbar = document.querySelector('.intake-toolbar').getBoundingClientRect();
					const gear = document.querySelector('.intake-toolbar button[aria-label="수집 설정"]').getBoundingClientRect();
					const overview = document.querySelector('.intake-overview');
					const filters = overview.querySelector('.intake-filters').getBoundingClientRect();
					const info = overview.querySelector('.intake-summary').getBoundingClientRect();
					const aligned = Math.abs((filters.top + filters.height / 2) - (info.top + info.height / 2)) <= 1;
					overview.scrollLeft = overview.scrollWidth;
					const infoEnd = overview.querySelector('.intake-summary').getBoundingClientRect().right;
					overview.scrollLeft = 0;
					if (Math.abs(gear.right - toolbar.right) > 1 || Math.abs(gear.top - toolbar.top) > 1 ||
						!aligned || filters.right > info.left || infoEnd > overview.getBoundingClientRect().right + 1 ||
						(innerWidth >= 1440 && overview.scrollWidth > overview.clientWidth)) return false;
				const header = table.querySelector('th');
				table.scrollTop = 0;
				const headerTop = header.getBoundingClientRect().top;
				table.scrollTop = table.scrollHeight;
				const last = table.querySelector('tbody tr:last-child button').getBoundingClientRect();
				const bounds = table.getBoundingClientRect();
				const footer = document.querySelector('.intake-pagination').getBoundingClientRect();
				return page.scrollHeight <= page.clientHeight + 1 && document.documentElement.scrollWidth <= innerWidth + 1 &&
					table.scrollTop > 0 && Math.abs(header.getBoundingClientRect().top - headerTop) <= 1 &&
					last.top >= bounds.top && last.bottom <= bounds.bottom + 1 && last.right <= bounds.right + 1 &&
					footer.bottom <= innerHeight;
			})()`),
				`intake viewport at ${width}×600`,
			);
		}
		await app.evaluate(`${button("다음 신작")}.click()`);
		await app.until(
			"document.querySelectorAll('.intake-table tbody tr[data-source-key]').length===1",
		);
		const key = await app.evaluate(
			"document.querySelector('.intake-table tbody tr').dataset.sourceKey",
		);
		await chooseIntakeAction(app, key, "목록에서 삭제");
		await app.until("document.querySelector('[role=\"alertdialog\"][open]')");
		await app.evaluate(
			"Array.from(document.querySelectorAll('dialog[open] button')).find(b=>b.textContent==='취소').click()",
		);
		await app.until("!document.querySelector('[role=\"alertdialog\"][open]')");
		assert.equal(
			db.prepare("SELECT count(*) AS n FROM intake_dismissals").get().n,
			0,
		);
		await chooseIntakeAction(app, key, "목록에서 삭제");
		await app.until("document.querySelector('[role=\"alertdialog\"][open]')");
		await app.evaluate(`${button("목록에서 삭제")}.click()`);
		await app.until(
			"document.querySelectorAll('.intake-table tbody tr[data-source-key]').length===50 && document.querySelector('.intake-pagination').textContent.includes('/ 50건')",
		);
		await app.until(
			"document.activeElement?.matches('.intake-table tbody button[aria-haspopup=menu]')",
		);
		assert.equal(
			db.prepare("SELECT count(*) AS n FROM intake_items").get().n,
			52,
		);
		assert.equal(
			db
				.prepare(
					"SELECT count(*) AS n FROM intake_dismissals WHERE source_key=?",
				)
				.get(key).n,
			1,
		);
		const remaining = await app.evaluate(
			"document.querySelector('.intake-table tbody tr[data-state=pending]').dataset.sourceKey",
		);
		await navigate(app, "설정", "경로");
		complete.run(remaining);
		await navigate(app, "수집·다운로드");
		await app.until(
			"document.querySelectorAll('.intake-table tbody tr[data-source-key]').length===50 && document.querySelector('.intake-pagination')?.textContent.includes('/ 50건') && document.querySelector('.intake-summary')?.textContent.includes('검토 등록 2건')",
		);
		await navigate(app, "설정", "경로");
		db.exec(
			"INSERT INTO intake_runs(id,stop_url,state) VALUES('next-discovery','https://e-hentai.org/g/100/aaaaaaaaaa/','complete')",
		);
		db.exec(
			"INSERT INTO intake_items(source_key,gid,token,url,title,metadata_json,run_id,state) VALUES('next-discovery','9000020000','aaaaaaaaaa','https://e-hentai.org/g/9000020000/aaaaaaaaaa/','다음 회차','{}','next-discovery','conflict')",
		);
		await navigate(app, "수집·다운로드");
		await app.until(
			"document.querySelector('.intake-table tr[data-state=conflict]')?.textContent.includes('확인 필요') && document.querySelector('.intake-pagination').textContent.includes('/ 1건')",
		);
		await app.evaluate(`${button("기존 기록")}.click()`);
		await app.until(
			"document.querySelectorAll('.intake-table tbody tr[data-state=ready]').length===2 && document.querySelector('.intake-pagination').textContent.includes('/ 50건')",
		);
		await app.evaluate(`${button("제외 1건")}.click()`);
		await app.until(
			"document.querySelector('.intake-table [data-state=excluded]')?.textContent.includes('other:exclude')",
		);
		await app.evaluate(
			`${button("수집 설정", ".intake-toolbar button")}.click()`,
		);
		await app.until(
			"Boolean(document.querySelector('.settings-page fieldset[aria-label=\"수집 조건\"]'))",
		);
		// Keep this isolated profile unable to start a crawl even if the stop control fails.
		db.prepare(
			"INSERT OR REPLACE INTO app_settings(key,value) VALUES('intake',?)",
		).run(
			JSON.stringify({
				cursorUrl: "https://e-hentai.org/g/100/aaaaaaaaaa/",
				downloadRoot: path.join(directory, "unavailable"),
				downloaderDir: directory,
				preferred: [],
				excluded: [],
				autoStart: false,
			}),
		);
		const activeKey = db
			.prepare(
				"SELECT source_key FROM visible_intake_items WHERE run_id='scroll-check' AND state='pending' ORDER BY priority LIMIT 1",
			)
			.get().source_key;
		db.prepare(
			"UPDATE intake_items SET state='downloading' WHERE source_key=?",
		).run(activeKey);
		await navigate(app, "수집·다운로드");
		await app.evaluate(`${button("다운로드 50건")}.click()`);
		const activeFirst = `document.querySelector('.intake-table tbody tr:first-child[data-state=downloading]')?.dataset.sourceKey === ${JSON.stringify(activeKey)}`;
		await app.until(activeFirst);
		const start = button("수집 시작", ".intake-toolbar button");
		const resume = button("이어서", ".intake-toolbar button");
		const stop = button("중단", ".intake-toolbar button");
		await app.until(
			`${start}?.matches(':enabled:not([aria-disabled=true])') && !${stop}`,
		);
		await app.evaluate(`(() => {
			const first = ${start};
			first.focus();
			const before = first.getBoundingClientRect();
			const observer = new MutationObserver(() => {
				const cancel = ${stop};
				if (!cancel) return;
				observer.disconnect();
				const after = cancel.getBoundingClientRect();
				window.intakeSwappedInPlace = (${activeFirst}) && cancel === first && document.activeElement === first &&
					!${start} && before.left === after.left && before.width === after.width;
				cancel.click();
			});
			observer.observe(document.querySelector('.intake-toolbar'), {childList:true, subtree:true, characterData:true});
			first.click();
		})()`);
		await app.until(
			`window.intakeSwappedInPlace && ${resume}?.matches(':enabled:not([aria-disabled=true])') && !${stop}`,
		);
		await app.stop();
		db.prepare(
			"UPDATE intake_items SET state='pending' WHERE source_key=?",
		).run(activeKey);
		app = await openDesktop(directory, "intake-workspace-resume");
		await app.until(resume);
		assert.equal(db.prepare("SELECT count(*) n FROM intake_runs").get().n, 3);
		assert(!fs.existsSync(path.join(directory, "intake-dispatch.sqlite")));
		return {
			sameStartStopButton: true,
			resumeAfterRestart: true,
			activeDownloadsFirstAcrossPages: true,
			activeHistoryDownloadFirstDuringCollection: true,
			settingsAndOverviewLayout: true,
			tableOnly: true,
			layouts: [375, 768, 1440],
			cancelPreserved: true,
			deletionRetained: true,
			previousPageRestored: true,
			completedEntriesOnDownloadPage: true,
			emptyRunPreserved: true,
			previousDiscoveryInHistory: true,
		};
	} finally {
		db.close();
		await app.stop();
	}
}

async function curationFlow(directory) {
	const app = await openDesktop(directory, "curation");
	await navigate(app, "장서");
	const db = new DatabaseSync(path.join(directory, "catalog.sqlite"), {
		readOnly: true,
	});
	const click = async (selector, label) => {
		const b = button(label, selector);
		await app.until(
			`Boolean(${b}) && !${b}.matches(':disabled,[aria-disabled="true"]') && document.querySelector('.curation-panel')?.getAttribute('aria-busy')!=='true'`,
		);
		await app.evaluate(`${b}.click()`);
	};
	try {
		await navigate(app, "작품 정리");
		await app.until(
			"document.querySelector('.quick-curation-content')?.getAttribute('aria-busy')==='false'",
		);
		await navigate(app, "장서");
		await inputValue(app, 'input[aria-label="장서 검색"]', "");
		await app.until(
			"document.querySelector('.library-browser')?.getAttribute('aria-busy')==='false' && document.querySelectorAll('.book-row').length>1",
		);
		// Select through the ordinary list; these fixture files have the same image pages.
		const visible = await app.evaluate(
			"Array.from(document.querySelectorAll('.book-row')).map(b=>b.value)",
		);
		const available = visible.filter(
			(id) =>
				db.prepare("SELECT file_state FROM files WHERE id=?").get(id)
					.file_state === "available",
		);
		const [chosen, target] = available;
		assert(chosen && target);
		await app.evaluate(
			`Array.from(document.querySelectorAll('.book-row')).find(b=>b.value===${JSON.stringify(chosen)}).click()`,
		);
		await openWorkManager(app, "판본·관계");
		await app.until(
			"document.querySelector('.book-organization input[aria-label=\"작품 작가\"]')",
		);
		await app.evaluate(
			"Array.from(document.querySelectorAll('.book-organization details')).find(e=>e.textContent.includes('다른 장서와 관계 지정·페이지 비교')).open=true",
		);
		await inputValue(app, 'input[aria-label="비교할 장서 검색"]', "");
		await click(".book-organization button", "비교 대상 찾기");
		await chooseOption(app, "#curation-compare-target", target.slice(-8), true);
		await click(".book-organization button", "관계 직접 지정");
		await app.until(
			"document.querySelector('.book-organization')?.getAttribute('aria-busy')==='false' && document.querySelector('.book-organization')?.textContent.includes('관계 후보를 준비했습니다.')",
		);
		await click(".book-organization button", "선택 파일과 비교");
		await app.until(
			`${pageDifference(".book-organization", "unchanged")}==='1'`,
		);
		const id = await app.evaluate(
			"Array.from(document.querySelectorAll('.book-organization .relation-card')).find(c=>c.querySelector('.page-evidence')).dataset.relationId",
		);
		await click(
			`.book-organization [data-relation-id="${id}"] button`,
			"이 관계로 승인",
		);
		await app.until(
			`document.querySelector('.book-organization [data-relation-id="${id}"] header')?.textContent.includes('승인됨')`,
		);
		const grouped = db
			.prepare(
				"SELECT count(DISTINCT group_id) n FROM edition_groups WHERE edition_id IN (SELECT edition_id FROM files WHERE id IN (?,?))",
			)
			.get(chosen, target).n;
		assert.equal(grouped, 1);
		await click(".review-organization-dialog [role=tab]", "작가");
		await inputValue(app, 'input[aria-label="작품 작가"]', "통합 검증 작가");
		await click(".book-organization button", "작가 저장");
		await app.until(
			"document.querySelector('.book-detail .review-artist-list')?.textContent.includes('통합 검증 작가')",
		);
		await click(".review-organization-dialog [role=tab]", "시리즈");
		await inputValue(
			app,
			'input[aria-label="작품 시리즈 검색"]',
			"시리즈 검증",
		);
		await inputValue(app, 'input[aria-label="시리즈 순서"]', "2");
		await click(".book-organization button", "새 시리즈로 편입");
		await app.until(
			"document.querySelector('.book-organization')?.textContent.includes('시리즈 검증 · 순서 2')",
		);
		await navigate(app, "작품 정리", "시리즈");
		await click(".quick-curation-panel button", "등록 시리즈 관리");
		await app.until(
			"document.querySelector('.shelf-grid')?.textContent.includes('시리즈 검증')",
		);
		await app.evaluate(
			"Array.from(document.querySelectorAll('.shelf-grid button')).find(b=>b.textContent.includes('시리즈 검증')).click()",
		);
		await app.until(
			"document.querySelector('.library-browser')?.getAttribute('aria-busy')==='false' && document.querySelector('.library-browser').dataset.total==='2'",
		);
		for (const width of [375, 768, 1440]) {
			await app.rpc("Emulation.setDeviceMetricsOverride", {
				width,
				height: 900,
				deviceScaleFactor: 1,
				mobile: false,
			});
			assert(
				await app.evaluate(
					"document.documentElement.scrollWidth<=innerWidth+1",
				),
				`curation layout ${width}`,
			);
			const shot = await app.rpc("Page.captureScreenshot", { format: "png" });
			fs.writeFileSync(
				path.join(area, `curation-${width}.png`),
				Buffer.from(shot.data, "base64"),
			);
		}
		await app.evaluate(
			`Array.from(document.querySelectorAll('.book-row')).find(b=>b.value===${JSON.stringify(chosen)}).click()`,
		);
		await openWorkManager(app, "판본·관계");
		await app.until(
			`document.querySelector('.book-organization [data-relation-id="${id}"] header')?.textContent.includes('승인됨')`,
		);
		await click(
			`.book-organization [data-relation-id="${id}"] button`,
			"판단 해제",
		);
		await app.until(
			`document.querySelector('.book-organization [data-relation-id="${id}"] header')?.textContent.includes('검토 대기')`,
		);
		await navigate(app, "장서");
		await app.until("document.querySelector('.book-row')");
		await app.evaluate(
			`Array.from(document.querySelectorAll('.book-row')).find(b=>b.value===${JSON.stringify(chosen)}).click()`,
		);
		await openWorkManager(app, "판본·관계");
		await app.until(
			`document.querySelector('.book-organization [data-relation-id="${id}"] header')?.textContent.includes('검토 대기')`,
		);
		await click(
			`.book-organization [data-relation-id="${id}"] button`,
			"관계 아님",
		);
		await app.until(
			`document.querySelector('.book-organization [data-relation-id="${id}"] header')?.textContent.includes('거절됨')`,
		);
		await click(
			`.book-organization [data-relation-id="${id}"] button`,
			"이 관계로 승인",
		);
		await app.until(
			`document.querySelector('.book-organization [data-relation-id="${id}"] header')?.textContent.includes('승인됨')`,
		);
		await navigate(app, "작품 정리", "정보 보완");
		await click(".quick-curation-panel button", "작가 표기 통합");
		await app.until(
			"Array.from(document.querySelectorAll('.curation-panel summary')).some(e=>e.textContent.includes('다른 표기'))",
		);
		await app.evaluate(
			"Array.from(document.querySelectorAll('.curation-panel details')).find(e=>e.textContent.includes('작가의 다른 표기')).open=true",
		);
		await inputValue(
			app,
			'input[aria-label="기존 작가 표기"]',
			"통합 검증 작가",
		);
		await inputValue(app, 'input[aria-label="통합 작가명"]', "작가 별칭 검증");
		await click(".curation-panel button", "표기 통합");
		await app.until(
			"document.querySelector('.shelf-grid')?.textContent.includes('작가 별칭 검증')",
		);
		await app.evaluate(
			"Array.from(document.querySelectorAll('.shelf-grid button')).find(b=>b.textContent.includes('작가 별칭 검증')).click()",
		);
		await app.until(
			"document.querySelector('.library-browser')?.getAttribute('aria-busy')==='false' && document.querySelector('.library-browser').dataset.total==='2'",
		);
		assert(
			db
				.prepare("SELECT count(*) n FROM relation_history WHERE relation_id=?")
				.get(id).n >= 4,
		);
		return {
			relation: id,
			fileId: chosen,
			other: target,
			grouped: true,
			series: true,
			manualArtist: true,
			resetAndReject: true,
			authorAlias: true,
			layouts: true,
		};
	} finally {
		db.close();
		await app.stop();
	}
}

async function realCurationFlow(directory) {
	const instance = await openDesktop(directory, "curation-real-copy");
	const db = new DatabaseSync(path.join(directory, "catalog.sqlite"), {
		readOnly: true,
	});
	try {
		await openRevisionReview(instance);
		await instance.until(
			"document.querySelector('.revision-review .quick-curation-content, .revision-review .held-revision-list')",
			600,
		);
		const ordinary = button("일반 후보", ".revision-review button");
		if (await instance.evaluate(`Boolean(${ordinary})`))
			await instance.evaluate(`${ordinary}.click()`);
		await instance.until(
			"document.querySelector('.quick-curation-content')?.getAttribute('aria-busy')==='false'",
			600,
		);
		const { result, exceptionDetails } = await instance.rpc(
			"Runtime.evaluate",
			{
				expression:
					"window.__TAURI_INTERNALS__.invoke('curation_quick_queue',{kind:'revision',filter:'pending',offset:0})",
				awaitPromise: true,
				returnByValue: true,
			},
		);
		assert(!exceptionDetails);
		const list = result.value;
		if (list.total === 0) {
			await instance.until(
				"document.querySelector('.revision-review .quick-curation-content fieldset small')?.textContent==='0개'",
			);
			return { pending: 0 };
		}
		const operations = db.prepare(
			"SELECT count(*) AS n FROM quick_curation_operations",
		);
		const beforeOperations = operations.get().n;
		let sample;
		for (const candidate of list.items) {
			const files = candidate.books.map(({ fileId }) =>
				db
					.prepare(
						"SELECT id,current_path,file_size FROM files WHERE id=? AND file_state='available' AND file_size<200000000",
					)
					.get(fileId),
			);
			if (
				files.length === 2 &&
				files.every(
					(file) =>
						file &&
						/\.(zip|cbz)$/i.test(file.current_path) &&
						fs.existsSync(file.current_path),
				)
			) {
				sample = { candidate, files };
				break;
			}
		}
		assert(sample, "Representative available ZIP pair in the revision queue");
		const { candidate, files } = sample;
		const before = files.map((file) => hash(file.current_path));
		const label = `${candidate.books.map((book) => book.title).join(" · ")} · 개정판 비교`;
		const control = button(label, ".quick-candidate-table button");
		await instance.until(control);
		await instance.evaluate(`${control}.click()`);
		await instance.until(
			"document.querySelector('.revision-review .quick-curation-page .revision-comparison')",
			1200,
		);
		assert.deepEqual(
			files.map((file) => hash(file.current_path)),
			before,
		);
		assert.equal(operations.get().n, beforeOperations);
		return {
			files: db.prepare("SELECT count(*) AS n FROM files").get().n,
			candidate: candidate.id,
			summary: await instance.evaluate(
				"document.querySelector('.revision-review .quick-curation-page .revision-summary').textContent",
			),
			archivesUnchanged: true,
		};
	} finally {
		db.close();
		await instance.stop();
	}
}

async function screeningFlow() {
	const profile = fixtureProfile("screening-full-list");
	const directory = path.join(scratch, "screening-full-list-data");
	const storage = path.join(scratch, "screening-storage");
	const call = async (...args) =>
		JSON.parse(
			(
				await execute(cli, [...args, "--data-dir", directory], {
					windowsHide: true,
				})
			).stdout,
		);
	const plan = await call("import-legacy", "preview", profile);
	await call("import-legacy", "apply", plan.importId);
	fs.mkdirSync(storage);
	await call("storage", storage);
	const db = new DatabaseSync(path.join(directory, "catalog.sqlite"));
	db.exec("UPDATE files SET collection='new'");
	const originals = db.prepare("SELECT id,current_path FROM files").all();
	const files = new Map(
		originals.map((f) => [
			f.id,
			{ path: f.current_path, hash: hash(f.current_path) },
		]),
	);
	const rows = "Array.from(document.querySelectorAll('.screening-work'))";
	const ready =
		"document.querySelector('.review-screening')?.getAttribute('aria-busy')==='false'";
	let app = await openDesktop(directory, "screening-full-list");
	async function click(label) {
		const buttonNode = button(label);
		await app.until(
			`Boolean(${buttonNode}) && !${buttonNode}.matches(':disabled,[aria-disabled=true]')`,
		);
		await app.evaluate(`${buttonNode}.click()`);
	}
	try {
		await navigate(app, "신작 검토");
		await app.until(`${ready} && ${rows}.length===65`);
		assert.equal(
			await app.evaluate(
				"document.querySelectorAll('.review-screening input[type=checkbox]:not([role=switch])').length",
			),
			0,
		);
		assert.equal(
			await app.evaluate(
				`Boolean(${button("다음 페이지", ".review-screening button")})`,
			),
			false,
		);
		await chooseOption(app, "#screening-sort", "제목순");
		await app.until(
			`${ready} && document.querySelector('#screening-sort')?.textContent.includes('제목순')`,
		);
		const titles = await app.evaluate(
			`${rows}.map(row=>row.querySelector('strong').textContent)`,
		);
		assert.deepEqual(
			titles,
			[...titles].sort(
				new Intl.Collator("ko", { numeric: true, sensitivity: "base" }).compare,
			),
		);
		for (const sort of ["등록순", "추천순", "제목순"]) {
			await chooseOption(app, "#screening-sort", sort);
			await app.until(
				`${ready} && document.querySelector('#screening-sort')?.textContent.includes(${JSON.stringify(sort)})`,
			);
		}
		const order = await app.evaluate(`${rows}.map(row=>row.value)`);
		assert.deepEqual(new Set(order), new Set(files.keys()));
		const rowFor = (id) =>
			`document.querySelector('.screening-work[value='+CSS.escape(${JSON.stringify(id)})+']')`;
		const target = rowFor(order[41]);
		const hiddenIds = order.slice(41, 43);
		const next = rowFor(order[43]);
		const rowOffset = (row) =>
			`${row}.closest('li').getBoundingClientRect().top - document.querySelector('.screening-scroll').getBoundingClientRect().top`;
		await app.evaluate(`${rows}[40].focus()`);
		await pressKey(app, "ArrowDown", 40);
		await app.until(`document.activeElement===${target}`);
		assert(
			await app.evaluate(`(() => {
			const work=document.activeElement;
			return work.matches(':focus-visible') && getComputedStyle(work).outlineStyle==='none'
				&& getComputedStyle(work,'::after').outlineStyle==='solid'
				&& document.querySelectorAll('.screening-card :focus-visible').length===1;
		})()`),
			"Keyboard focus draws one ring on the active work",
		);
		const offset = await app.evaluate(rowOffset(target));
		const scrolled = "document.querySelector('.screening-scroll').scrollTop";
		assert((await app.evaluate(scrolled)) > 0);
		const requests =
			"performance.getEntriesByType('resource').filter(e=>e.name.endsWith('/reading_queue')).length";
		const beforeHide = await app.evaluate(requests);
		for (const [i, id] of hiddenIds.entries()) {
			const following = rowFor(order[42 + i]);
			await pressKey(app, "Delete", 46);
			await app.until(
				`!${rowFor(id)} && ${ready} && document.activeElement===${following}`,
			);
			assert(
				Math.abs((await app.evaluate(rowOffset(following))) - offset) <= 1,
			);
			assert.equal(hash(files.get(id).path), files.get(id).hash);
		}
		assert.equal(await app.evaluate(`${rows}.length`), 63);
		assert.equal(await app.evaluate(requests), beforeHide);
		await chooseOption(app, "#screening-sort", "등록순");
		await app.until(`${ready} && ${rows}.length===63 && !${target}`);
		const beforeRefresh = await app.evaluate(requests);
		await click("새로고침");
		await app.until(
			"document.querySelector('.workspace-content').getAttribute('aria-busy')==='false'",
		);
		assert.equal(await app.evaluate(requests), beforeRefresh);
		assert.equal(await app.evaluate(`${rows}.length`), 63);
		await chooseOption(app, "#screening-sort", "제목순");
		await app.until(`${ready} && ${rows}.length===63 && !${target}`);
		await app.evaluate(`${next}.focus()`);
		const beforeReload = await app.evaluate(requests);
		const beforeReloadOffset = await app.evaluate(rowOffset(next));
		await click("다시 불러오기");
		await app.until(
			`${ready} && ${rows}.length===65 && ${next}.getAttribute('aria-pressed')==='true'`,
		);
		assert((await app.evaluate(requests)) > beforeReload);
		assert(
			Math.abs((await app.evaluate(rowOffset(next))) - beforeReloadOffset) <= 1,
		);
		await app.evaluate(`${target}.focus()`);
		await pressKey(app, "Delete", 46);
		await app.until(
			`!${target} && document.activeElement===${rowFor(order[42])}`,
		);
		const lastFocus = db.prepare(
			"SELECT anchor_file_id,anchor_focused,sort_order,excluded_json FROM review_screening WHERE id=1",
		);
		for (
			let attempt = 0;
			attempt < 40 && lastFocus.get()?.anchor_file_id !== order[42];
			attempt++
		)
			await delay(50);
		assert.deepEqual(
			{ ...lastFocus.get() },
			{
				anchor_file_id: order[42],
				anchor_focused: 1,
				sort_order: "title",
				excluded_json: "[]",
			},
		);
		db.prepare("UPDATE review_screening SET excluded_json=? WHERE id=1").run(
			JSON.stringify(hiddenIds),
		);
		await app.stop();
		app = await openDesktop(directory, "screening-full-list-resume");
		await app.until(`${ready} && ${rows}.length===65 && Boolean(${target})`);
		await app.until(`document.activeElement===${rowFor(order[42])}`);
		assert(
			(
				await app.evaluate(
					"document.querySelector('#screening-sort').textContent",
				)
			).includes("제목순"),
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
				const cards = Array.from(document.querySelectorAll('.screening-card'), card=>card.getBoundingClientRect());
				return cards.length===65 && cards.every((card,index)=>index===0 || card.top>=cards[index-1].bottom-1 && Math.abs(card.left-cards[0].left)<=1) && document.documentElement.scrollWidth<=innerWidth+1;
			})()`),
				`All 65 works form one column at ${width}px`,
			);
		}
		await app.evaluate(`${target}.click()`);
		await app.until(`${target}.getAttribute('aria-pressed')==='true'`);
		assert.equal(
			await app.evaluate(
				"Boolean(document.querySelector('dialog[open][aria-label=\"작품 정보\"]'))",
			),
			false,
		);
		await app.evaluate(
			`${target}.closest('li').querySelector('.screening-details').click()`,
		);
		await app.until(
			"document.querySelector('.book-detail h2')?.textContent?.trim().length>0",
		);
		await app.until(
			"document.activeElement===document.querySelector('#screening-inspector')",
		);
		await app.rpc("Emulation.setDeviceMetricsOverride", {
			width: 375,
			height: 812,
			deviceScaleFactor: 1,
			mobile: false,
		});
		await app.until(
			"!document.querySelector('.screening-panes #screening-inspector')",
		);
		await app.evaluate(`${target}.click()`);
		await app.until(
			"document.querySelector('.screening-detail-dialog[open] .book-detail h2')",
		);
		await click("상세 닫기");
		await app.until(`document.activeElement===${target}`);
		await app.rpc("Emulation.setDeviceMetricsOverride", {
			width: 1440,
			height: 900,
			deviceScaleFactor: 1,
			mobile: false,
		});
		await app.until(
			"document.querySelector('.screening-panes #screening-inspector')",
		);
		const probe = await buildViewerProbe("screening-viewer");
		db.prepare(
			"INSERT INTO app_settings(key,value) VALUES('viewer_path',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
		).run(probe.viewerPath);
		await app.evaluate(`${target}.focus()`);
		await pressKey(app, "Enter", 13);
		await assertViewerOpened(probe.receipt, files.get(order[41]).path);
		await app.until(
			`Boolean(${button("파일 영구삭제", "#screening-inspector button")})`,
		);
		await app.evaluate(`${target}.focus()`);
		await pressKey(app, "Delete", 46, 8);
		const dialog = "document.querySelector('.archive-delete-dialog[open]')";
		await app.until(
			`${dialog}?.textContent.toLowerCase().includes(${JSON.stringify(displayPathForCheck(files.get(order[41]).path))}) && document.activeElement===${button("영구삭제", ".archive-delete-dialog button")}`,
		);
		await pressKey(app, "Escape", 27);
		await app.until(`!${dialog} && document.activeElement===${target}`);
		assert.equal(hash(files.get(order[41]).path), files.get(order[41]).hash);
		for (const id of hiddenIds) {
			await pressKey(app, "Delete", 46);
			await app.until(`!${rowFor(id)}`);
		}
		await click("남은 작품 보관");
		await app.until(
			"document.querySelector('.session-candidate-list,.session-summary')",
		);
		const draft = JSON.parse(
			db
				.prepare("SELECT draft_json FROM review_sessions WHERE status='draft'")
				.get().draft_json,
		).session;
		const visibleIds = order.filter((id) => !hiddenIds.includes(id));
		assert.deepEqual(new Set(draft.excludedFileIds), new Set(hiddenIds));
		assert.deepEqual(
			new Set(draft.scope.map((f) => f.fileId)),
			new Set(visibleIds),
		);
		assert.equal(db.prepare("SELECT count(*) n FROM file_reviews").get().n, 0);
		for (const { path: file, hash: digest } of files.values())
			assert.equal(hash(file), digest);
		const stageTitle =
			"document.querySelector('.session-heading h2')?.textContent";
		for (let stage = 0; stage < 3; stage++) {
			const title = await app.evaluate(stageTitle);
			if (title === "최종 미리보기") break;
			await app.until(
				"document.querySelector('.review-forward button:enabled:not([aria-disabled=true])')",
			);
			await app.evaluate(
				"document.querySelector('.review-forward button').click()",
			);
			await app.until(
				`${stageTitle} && ${stageTitle}!==${JSON.stringify(title)}`,
			);
		}
		await app.until("document.querySelector('.session-plan-table tbody tr')");
		const preview = await app.evaluate(
			"Array.from(document.querySelectorAll('.session-plan-table tbody tr'), row => row.dataset.file)",
		);
		assert.deepEqual(new Set(preview), new Set(visibleIds));
		await click("승인하고 적용");
		await app.until(`${stageTitle}==='실행 결과'`, 800);
		await click("검토 마치기");
		await app.until(
			`${ready} && ${rows}.length===0 && document.querySelector('.review-totals').textContent.includes('숨김 2편')`,
		);
		const after = db.prepare(
			"SELECT current_path, collection, file_state FROM files WHERE id=?",
		);
		for (const [id, original] of files) {
			const entry = after.get(id);
			assert.equal(entry.file_state, "available");
			assert.equal(hash(entry.current_path), original.hash);
			if (hiddenIds.includes(id)) {
				assert.equal(entry.collection, "new");
				assert.equal(entry.current_path, original.path);
			} else {
				assert.equal(entry.collection, "store");
				assert(
					displayPathForCheck(entry.current_path).startsWith(
						displayPathForCheck(storage) + path.sep,
					),
				);
				assert(!fs.existsSync(original.path));
			}
		}
		await click("다시 불러오기");
		await app.until(
			`${ready} && ${rows}.length===2 && ${target} && ${rowFor(order[42])}`,
		);
		await app.evaluate(`${target}.click()`);
		await app.until(
			`document.querySelector('#screening-inspector h2')?.textContent===${target}.getAttribute('aria-label')`,
		);
		await app.evaluate(
			`${button("파일 영구삭제", "#screening-inspector button")}.click()`,
		);
		const confirm = button("영구삭제", ".archive-delete-dialog button");
		await app.until(
			`${confirm}?.matches(':enabled:not([aria-disabled=true])')`,
		);
		await app.evaluate(`${confirm}.click()`);
		await app.until(
			`!${dialog} && !${target} && ${rows}.length===1 && document.activeElement===${rowFor(order[42])}`,
		);
		assert(!fs.existsSync(files.get(order[41]).path));
		assert.equal(
			db.prepare("SELECT file_state FROM files WHERE id=?").get(order[41])
				.file_state,
			"deleted",
		);
		const receipt = db
			.prepare("SELECT completed_at FROM new_archive_deletions WHERE file_id=?")
			.get(order[41]);
		assert(receipt.completed_at);
		assert.equal(hash(files.get(order[42]).path), files.get(order[42]).hash);
		return {
			scope: draft.scope.length,
			fullList: 65,
			temporarilyHidden: hiddenIds.length,
			permanentlyDeleted: 1,
			hideRestored: true,
			restart: true,
			keyboardViewer: true,
		};
	} finally {
		db.close();
		await app.stop();
	}
}

function displayPathForCheck(value) {
	return value.replace(/^\\\\\?\\/, "").toLowerCase();
}

async function realReadingFlow(sourceDirectory) {
	const directory = fs.mkdtempSync(path.join(scratch, "reading-snapshot-"));
	const file = path.join(directory, "catalog.sqlite");
	const source = new DatabaseSync(
		path.join(sourceDirectory, "catalog.sqlite"),
		{ readOnly: true },
	);
	try {
		const { backup } = await import("node:sqlite");
		await backup(source, file);
	} finally {
		source.close();
	}
	await cliStatus(directory);
	// Disable background filesystem operations on the snapshot before starting the desktop.
	const setup = new DatabaseSync(file);
	try {
		setup.exec(`UPDATE stored_archive_trash SET paused=1;
			DELETE FROM new_archive_deletions WHERE completed_at IS NULL;
			UPDATE app_settings SET value=json_set(value,'$.autoStart',json('false')) WHERE key='intake';
			UPDATE review_sessions SET status='cancelled' WHERE status IN ('approved','draft');
			UPDATE review_sessions SET dismissed=1 WHERE status='complete';
			DELETE FROM review_screening;`);
	} finally {
		setup.close();
	}
	const call = async (args) =>
		JSON.parse(
			(
				await execute(cli, [...args, "--data-dir", directory], {
					windowsHide: true,
				})
			).stdout,
		);
	const expected = await call(["reading"]);
	const db = new DatabaseSync(path.join(directory, "catalog.sqlite"), {
		readOnly: true,
	});
	const counts = () => ({
		files: db.prepare("SELECT count(*) n FROM files").get().n,
		reviews: db.prepare("SELECT * FROM file_reviews ORDER BY file_id").all(),
		relations: db
			.prepare("SELECT * FROM relation_history ORDER BY relation_id,version")
			.all(),
		executions: db
			.prepare("SELECT id,state FROM staged_review_executions ORDER BY id")
			.all(),
		quickDecisions: db
			.prepare("SELECT * FROM quick_curation_operations ORDER BY candidate_id")
			.all(),
		series: db
			.prepare("SELECT * FROM series_members ORDER BY series_id,work_id")
			.all(),
		revision: db.prepare("SELECT revision FROM catalog_meta").get().revision,
	});
	const before = counts();
	const ids = expected.items.map((item) => item.entry.fileId);
	while (ids.length < expected.total) {
		const page = await call([
			"reading",
			"--order",
			"personalized",
			"--offset",
			String(ids.length),
		]);
		assert.equal(page.total, expected.total);
		assert(page.items.length > 0);
		ids.push(...page.items.map((item) => item.entry.fileId));
	}
	const instance = await openDesktop(directory, "reading-real-copy");
	try {
		const started = performance.now();
		await navigate(instance, "신작 검토");
		const ready =
			"document.querySelector('.review-screening')?.getAttribute('aria-busy')==='false'";
		await instance.until(
			`${ready} && Number(document.querySelector('.review-screening').dataset.total)===${expected.total} && document.querySelectorAll('.screening-work').length===${expected.total}`,
			1200,
		);
		const elapsedMs = Math.round(performance.now() - started);
		const readIds = () =>
			instance.evaluate(
				"Array.from(document.querySelectorAll('.screening-work'),b=>b.value)",
			);
		const visible = await readIds();
		assert.deepEqual(visible, ids);
		if (ids.length) {
			await instance.evaluate(
				"document.querySelector('.screening-details').click()",
			);
			await instance.until("document.querySelector('.book-detail h2')");
			if (
				await instance.evaluate(
					"Boolean(document.querySelector('.screening-detail-dialog[open]'))",
				)
			)
				await instance.evaluate(`${button("상세 닫기")}.click()`);
		}
		assert.deepEqual(counts(), before);
		return {
			files: before.files,
			total: expected.total,
			unavailable: expected.unavailable,
			profile: expected.profile,
			completeList: true,
			elapsedMs,
			verifiedAgainstCli: true,
			sourceReadOnly: true,
		};
	} finally {
		db.close();
		await instance.stop();
	}
}

async function catalogActionsFlow() {
	const profile = fixtureProfile("catalog-actions-legacy");
	const wideCover = path.join(profile, "books", "7.zip");
	const noCover = path.join(profile, "books", "6.zip");
	execFileSync(
		"powershell.exe",
		[
			"-NoProfile",
			"-NonInteractive",
			"-Command",
			`$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem,System.Drawing
$zip = [IO.Compression.ZipFile]::Open($env:ROSEMARY_TEST_WIDE_COVER, 'Update')
try {
	$entry = $zip.GetEntry('page001.png')
	$stream = $entry.Open()
	$image = [Drawing.Image]::FromStream($stream)
	try {
		$image.RotateFlip('Rotate90FlipNone')
		$wide = [IO.MemoryStream]::new()
		$image.Save($wide, [Drawing.Imaging.ImageFormat]::Png)
	} finally { $image.Dispose(); $stream.Dispose() }
	$entry.Delete()
	$page = $zip.CreateEntry('wide.png').Open()
	try { $wide.Position = 0; $wide.CopyTo($page) } finally { $page.Dispose(); $wide.Dispose() }
} finally { $zip.Dispose() }
$zip = [IO.Compression.ZipFile]::Open($env:ROSEMARY_TEST_NO_COVER, 'Update')
try {
	$zip.GetEntry('page001.png').Delete()
	$zip.CreateEntry('notes.txt').Open().Dispose()
} finally { $zip.Dispose() }`,
		],
		{
			windowsHide: true,
			env: {
				...process.env,
				ROSEMARY_TEST_WIDE_COVER: wideCover,
				ROSEMARY_TEST_NO_COVER: noCover,
			},
		},
	);
	const seed = new DatabaseSync(path.join(profile, "crawler.sqlite"));
	for (const archive of [wideCover, noCover]) {
		const s = fs.statSync(archive, { bigint: true });
		seed
			.prepare("UPDATE managed_library_files SET stamp=? WHERE path=?")
			.run([s.dev, s.ino, s.size, s.mtimeNs, s.ctimeNs].join(":"), archive);
	}
	seed.close();
	const directory = path.join(scratch, "catalog-actions");
	const call = async (args) =>
		JSON.parse(
			(
				await execute(cli, [...args, "--data-dir", directory], {
					windowsHide: true,
				})
			).stdout,
		);
	const preview = await call(["import-legacy", "preview", profile]);
	await call(["import-legacy", "apply", preview.importId]);
	const db = new DatabaseSync(path.join(directory, "catalog.sqlite"));
	const file = (n) =>
		db
			.prepare(
				"SELECT f.id,f.current_path,f.edition_id FROM files f JOIN editions e ON e.id=f.edition_id JOIN works w ON w.id=e.work_id WHERE w.display_title=?",
			)
			.get(`검증 도서 A${String(n).padStart(3, "0")}X`);
	const [newBook, retained, following, afterFollowing] = [8, 9, 10, 11].map(
		file,
	);
	const retainedHash = hash(retained.current_path);
	db.prepare("INSERT INTO edition_tags VALUES(?,'other','카드 검증')").run(
		retained.edition_id,
	);
	let app = await openDesktop(directory, "catalog-actions");
	const row = (f) =>
		"Array.from(" +
		catalogList +
		".querySelectorAll('.book-row')).find(r=>r.value===" +
		JSON.stringify(f.id) +
		")";
	const deleteDialog = "document.querySelector('.archive-delete-dialog[open]')";
	const select = async (book, focus = false) => {
		await app.until(`Boolean(${row(book)})`);
		await app.evaluate(`${row(book)}.click()`);
		if (focus) await app.evaluate(`${row(book)}.focus({preventScroll:true})`);
		await app.until(`${row(book)}?.getAttribute('aria-pressed')==='true'`);
	};
	try {
		await app.rpc("Emulation.setDeviceMetricsOverride", {
			width: 1440,
			height: 900,
			deviceScaleFactor: 1,
			mobile: false,
		});

		await navigate(app, "장서");
		const items = ".library-browser";
		const showTab = async (label) => {
			await app.evaluate(`${button(label, ".page-tabs [role=tab]")}.click()`);
		};
		const storedCount = (count) =>
			`${catalogReady} && document.querySelector('${items}').dataset.total==='${count}'`;
		const state = (book) =>
			db.prepare("SELECT file_state FROM files WHERE id=?").get(book.id)
				.file_state;
		const receipt = (book) =>
			db
				.prepare("SELECT * FROM stored_archive_trash WHERE file_id=?")
				.get(book.id);
		const staged = (entry) =>
			path.join(
				entry.root_path,
				".rosemary-trash",
				`${entry.operation_id}.trash`,
			);
		const confirm = async (name) => {
			await app.until(deleteDialog);
			await app.until(
				`${deleteDialog}.contains(document.activeElement) && document.activeElement.innerText.trim()==='취소'`,
			);
			await pressKey(app, "ArrowRight", 39);
			await app.until(
				`${deleteDialog}.contains(document.activeElement) && document.activeElement.innerText.trim()===${JSON.stringify(name)}`,
			);
			await pressKey(app, "Enter", 13);
		};
		const finished = (book) =>
			`!${deleteDialog} && document.activeElement?.value===${JSON.stringify(book.id)}`;
		const chooseTrash = async (book) => {
			await showTab("휴지통");
			const target = `document.querySelector('.trash-title[data-file-id="${book.id}"]')`;
			await app.until(target);
			await app.evaluate(`${target}.click()`);
		};
		await app.until(storedCount(48));
		const switchView = (label) =>
			button(label, '[aria-label="장서 표시 방식"] button');
		const gridDialog = "document.querySelector('.catalog-grid-dialog[open]')";
		const gridAction = (index, label) =>
			`Array.from(${catalogRow(index)}?.closest('li').querySelectorAll('.catalog-grid-actions button') ?? []).find(b=>b.textContent.trim()===${JSON.stringify(label)})`;
		const assertActionLayout = async () => {
			assert(
				await app.evaluate(`(() => {
					const card = ${catalogRow(0)};
					const view = ${gridAction(0, "보기")};
					const detail = ${gridAction(0, "상세")};
					if (!card || !view || !detail || card.contains(view) || card.contains(detail)) return false;
					const bounds = card.getBoundingClientRect();
					const viewBounds = view.getBoundingClientRect();
					const detailBounds = detail.getBoundingClientRect();
					return viewBounds.height >= 28 && detailBounds.height >= 28 &&
						viewBounds.top >= bounds.bottom && detailBounds.top === viewBounds.top &&
						viewBounds.right < detailBounds.left && detailBounds.right <= bounds.right &&
						detail.getAttribute('aria-haspopup') === 'dialog';
				})()`),
				"Astryx actions fit side by side below their card at this viewport",
			);
		};
		assert(
			await app.evaluate(
				`${switchView("목록")}?.getAttribute('aria-checked')==='true' && Boolean(${switchView("그리드")})`,
			),
			"The library has an accessible list and grid switch",
		);
		await app.evaluate(`${switchView("그리드")}.click()`);
		await app.until(
			`${catalogList}?.classList.contains('catalog-card-grid') && ${catalogRow(5)}?.getBoundingClientRect().top === ${catalogRow(0)}?.getBoundingClientRect().top && Boolean(${catalogRow(6)})`,
		);
		assert(
			await app.evaluate(`(() => {
				const list = ${catalogList};
				const first = ${catalogRow(0)};
				const sixth = ${catalogRow(5)};
				const next = ${catalogRow(6)};
				return !document.querySelector('.library-layout > .book-detail') &&
					first.offsetWidth > 100 && first.getBoundingClientRect().top === sixth.getBoundingClientRect().top &&
					next.getBoundingClientRect().top > first.getBoundingClientRect().top &&
					sixth.getBoundingClientRect().right <= list.getBoundingClientRect().right;
			})()`),
			"The desktop grid uses all six columns across the work area",
		);
		const captureGrid = async (name) => {
			const image = await app.rpc("Page.captureScreenshot", { format: "png" });
			fs.writeFileSync(
				path.join(area, name),
				Buffer.from(image.data, "base64"),
			);
		};
		await app.until(`${catalogRow(0)}.querySelector('img')?.naturalWidth > 0`);
		await assertActionLayout();
		await app.evaluate(`${catalogRow(0)}.click()`);
		await app.until(`${catalogRow(0)}?.getAttribute('aria-pressed')==='true'`);
		assert(
			await app.evaluate(
				`!${gridDialog} && document.activeElement===${catalogRow(0)}`,
			),
			"A single grid click selects and focuses the card without opening details",
		);
		const viewerProbe = await buildViewerProbe("grid-viewer-probe");
		db.prepare(
			"INSERT INTO app_settings(key,value) VALUES('viewer_path',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
		).run(viewerProbe.viewerPath);
		await pressKey(app, "Enter", 13);
		await assertViewerOpened(viewerProbe.receipt, file(1).current_path);
		assert(await app.evaluate(`!${gridDialog}`));
		fs.unlinkSync(viewerProbe.receipt);
		await app.until(
			`!${gridAction(1, "보기")}?.matches(':disabled,[aria-disabled=true]')`,
		);
		await app.evaluate(`${gridAction(1, "보기")}.click()`);
		await assertViewerOpened(viewerProbe.receipt, file(2).current_path);
		await app.until(
			`!${gridDialog} && ${catalogRow(1)}?.getAttribute('aria-pressed')==='true'`,
		);
		await captureGrid("library-grid-1440.png");
		await app.evaluate(`${catalogRow(0)}.focus()`);
		await pressKey(app, "ArrowRight", 39);
		await app.until(`document.activeElement===${catalogRow(1)}`);
		await pressKey(app, "ArrowDown", 40);
		await app.until(`document.activeElement===${catalogRow(7)}`);
		await pressKey(app, "End", 35);
		await app.until(`document.activeElement===${catalogRow(47)}`);
		const gridPosition = await app.evaluate(`${catalogList}.scrollTop`);
		assert(gridPosition > 0);
		await pressKey(app, " ", 32);
		assert(await app.evaluate(`!${gridDialog}`));
		await pressKey(app, "Tab", 9);
		await app.until(`document.activeElement===${gridAction(47, "보기")}`);
		await pressKey(app, "Tab", 9);
		await app.until(`document.activeElement===${gridAction(47, "상세")}`);
		await pressKey(app, "Enter", 13);
		await app.until(
			`${gridDialog}?.querySelector('.review-detail-title h2') && ${gridDialog}.querySelector('.book-thumbnail img')?.naturalWidth > 0`,
		);
		assert.equal(
			await app.evaluate(
				`${gridDialog}.querySelector('.review-detail-title h2').textContent`,
			),
			await app.evaluate(
				`${catalogRow(47)}.querySelector('.book-title').textContent`,
			),
		);
		await delay(450);
		await captureGrid("library-grid-detail.png");
		await pressKey(app, "Escape", 27);
		await app.until(
			`!${gridDialog} && document.activeElement===${catalogRow(47)}`,
		);
		assert.equal(await app.evaluate(`${catalogList}.scrollTop`), gridPosition);
		for (const [width, columns] of [
			[375, 2],
			[768, 3],
		]) {
			await app.rpc("Emulation.setDeviceMetricsOverride", {
				width,
				height: 900,
				deviceScaleFactor: 1,
				mobile: false,
			});
			await app.until(
				`innerWidth===${width} && new Set(Array.from(${catalogList}.querySelectorAll('li:not(.catalog-card-spacer)'), card=>card.offsetLeft)).size===${columns}`,
			);
			await app.evaluate(`${catalogList}.scrollTop=0`);
			await app.until(
				`innerWidth===${width} && Boolean(${catalogRow(columns)}) && ${catalogRow(columns - 1)}.getBoundingClientRect().top === ${catalogRow(0)}.getBoundingClientRect().top && ${catalogRow(columns)}.getBoundingClientRect().top > ${catalogRow(0)}.getBoundingClientRect().top`,
			);
			assert(
				await app.evaluate(
					"document.documentElement.scrollWidth <= innerWidth+1",
				),
			);
			await assertActionLayout();
			await captureGrid(`library-grid-${width}.png`);
		}
		await app.rpc("Emulation.setDeviceMetricsOverride", {
			width: 1440,
			height: 900,
			deviceScaleFactor: 1,
			mobile: false,
		});
		await app.evaluate(`${switchView("목록")}.click()`);
		await app.until(
			`!${catalogList}.classList.contains('catalog-card-grid') && document.querySelector('.library-layout > .book-detail')`,
		);
		await scrollLibrary(app, 0);
		assert(
			await app.evaluate(
				"!document.querySelector('#library-review-filter') && !document.querySelector('[aria-label=\"작품 판단\"]')",
			),
		);
		await scrollLibrary(app, 6);
		await select(retained, true);
		await app.until(
			`${row(file(7))}?.querySelector('img')?.naturalWidth > ${row(file(7))}?.querySelector('img')?.naturalHeight`,
		);
		await app.until(
			`${row(file(6))}?.querySelector('.book-thumbnail')?.textContent.includes('미리보기 없음')`,
		);
		assert(
			await app.evaluate(
				`[${row(file(7))}, ${row(file(6))}].every(row => row.closest('li').getBoundingClientRect().height===168)`,
			),
		);
		await app.until(
			`${row(following)}?.querySelector('img')?.naturalWidth > 0`,
		);
		const cover = await app.evaluate(
			`${row(following)}.querySelector('img').src`,
		);
		const scrollTop = await app.evaluate(`${catalogList}.scrollTop`);

		await pressKey(app, "Delete", 46);
		await app.until(deleteDialog);
		assert.equal(hash(retained.current_path), retainedHash);
		await pressKey(app, "Escape", 27);
		await app.until(finished(retained));
		await pressKey(app, "Delete", 46);
		await confirm("휴지통으로 이동");
		await app.until(finished(following));
		await app.until(storedCount(47));
		assert.equal(await app.evaluate(`${catalogList}.scrollTop`), scrollTop);
		assert.equal(
			await app.evaluate(`${row(following)}.querySelector('img').src`),
			cover,
		);
		assert.equal(state(retained), "trashed");
		assert.equal(state(newBook), "available");
		assert.equal(fs.existsSync(retained.current_path), false);
		const entry = receipt(retained);
		assert.equal(entry.phase, "held");
		assert.equal(entry.expires_at - entry.moved_at, 30 * 24 * 60 * 60);
		assert.equal(hash(staged(entry)), retainedHash);
		await app.evaluate(`${button("다시 불러오기")}.click()`);
		await app.until(
			`${storedCount(47)} && ${row(following)}?.getAttribute('aria-pressed')==='true'`,
		);
		assert.equal(await app.evaluate(`${catalogList}.scrollTop`), scrollTop);

		await chooseTrash(retained);
		assert.equal(
			await app.evaluate(
				"document.querySelector('.stored-trash-table .detail-path').textContent",
			),
			retained.current_path,
		);
		fs.writeFileSync(
			retained.current_path,
			"another archive must be preserved",
			{ flag: "wx" },
		);
		await app.evaluate(`${button("복원", ".stored-trash button")}.click()`);
		await app.until(
			"document.querySelector('.stored-trash [role=alert]') && document.querySelector('.stored-trash-table').textContent.includes('보류')",
		);
		assert.equal(
			fs.readFileSync(retained.current_path, "utf8"),
			"another archive must be preserved",
		);
		assert.equal(hash(staged(entry)), retainedHash);
		fs.unlinkSync(retained.current_path);
		await app.evaluate(`${button("복원", ".stored-trash button")}.click()`);
		await app.until(
			"document.querySelector('.stored-trash').textContent.includes('휴지통이 비어 있습니다')",
		);
		assert.equal(hash(retained.current_path), retainedHash);
		assert.equal(state(retained), "available");
		assert.equal(receipt(retained).phase, "restored");

		await showTab("전체");
		await app.until(storedCount(48));
		await scrollLibrary(app, 6);
		await select(following, true);
		await pressKey(app, "Delete", 46, 8);
		await confirm("영구삭제");
		await app.until(finished(afterFollowing));
		await app.until(storedCount(47));
		assert.equal(state(following), "deleted");
		assert.equal(fs.existsSync(following.current_path), false);
		assert.equal(
			db.prepare("SELECT count(*) AS n FROM file_reviews").get().n,
			0,
		);

		await select(afterFollowing, true);
		await pressKey(app, "Delete", 46);
		await confirm("휴지통으로 이동");
		await app.until(storedCount(46));
		await chooseTrash(afterFollowing);
		await app.evaluate(`${button("영구삭제", ".stored-trash button")}.click()`);
		await confirm("영구삭제");
		await app.until(
			"document.querySelector('.stored-trash').textContent.includes('휴지통이 비어 있습니다')",
		);
		assert.equal(state(afterFollowing), "deleted");
		assert(!fs.existsSync(staged(receipt(afterFollowing))));
		await showTab("전체");
		await app.until(storedCount(46));
		await scrollLibrary(app, 6);
		await select(retained);

		const follow = button("관심 작가 지정: 테스트 작가", ".book-detail button");
		await app.until(`Boolean(${follow})`);
		await app.evaluate(`${follow}.click()`);
		await app.until(
			catalogReady +
				" && " +
				button("관심 작가 해제: 테스트 작가", ".book-detail button"),
		);
		const tag = button("other:카드 검증", ".review-tag-trigger");
		await app.until(`${tag} && ${tag}.getAttribute('aria-disabled')!=='true'`);
		await app.evaluate(`${tag}.focus()`);
		await pressKey(app, "Enter", 13);
		const preferred =
			"Array.from(document.querySelectorAll('[role=menuitemradio]')).find(r=>r.textContent.trim()==='선호')";
		await app.until(
			`${preferred} && ${preferred}.getAttribute('aria-disabled')!=='true'`,
		);
		await app.evaluate(
			`performance.clearResourceTimings(); ${preferred}.click()`,
		);
		await app.until(
			"document.querySelector('.review-tag-section[aria-busy=false]') && performance.getEntriesByType('resource').some(e=>e.name.endsWith('/reading_set_tag_preference'))",
		);
		await app.until(catalogReady);
		assert(
			JSON.parse(
				db.prepare("SELECT value FROM app_settings WHERE key='intake'").get()
					?.value ?? "{}",
			).preferred?.includes("other:카드 검증"),
			"tag preference must persist before comparing ranked results",
		);
		const latest = db
			.prepare(
				"SELECT id FROM files WHERE file_state='available' AND collection<>'new' ORDER BY rowid DESC LIMIT 1",
			)
			.get().id;
		await chooseOption(app, "#catalog-sort", "최근 등록순");
		await app.until(
			catalogReady +
				" && " +
				catalogRow(0) +
				"?.value===" +
				JSON.stringify(latest),
		);
		await chooseOption(app, "#catalog-sort", "추천순");
		await app.until(
			catalogReady +
				" && " +
				catalogRow(0) +
				"?.value===" +
				JSON.stringify(retained.id),
		);
		await select(retained);
		await app.until(
			"document.querySelector('.review-score')?.textContent.includes('점')",
		);
		await app.evaluate(`${button("추천 근거", ".book-detail button")}.focus()`);
		await app.until(
			"document.querySelector('.review-reasons-tooltip')?.textContent.includes('관심 작가') && document.querySelector('.review-reasons-tooltip')?.textContent.includes('선호 태그')",
		);
		await pressKey(app, "Escape", 27);

		for (const width of [375, 768, 1440]) {
			await app.rpc("Emulation.setDeviceMetricsOverride", {
				width,
				height: 900,
				deviceScaleFactor: 1,
				mobile: false,
			});
			await app.until(
				(width < 1024 ? "!" : "") +
					"document.querySelector('.library-layout > .book-detail')",
			);
			await select(retained);
			await app.until(
				(width < 1024
					? "document.querySelector('.reading-dialog[open]')"
					: "document.querySelector('.library-layout > .book-detail')") +
					"?.querySelector('.review-detail-title')",
			);
			assert(
				await app.evaluate(
					"document.documentElement.scrollWidth<=innerWidth+1",
				),
			);
			if (width < 1024) {
				const viewer = button("반디뷰로 열기", ".reading-dialog button");
				await app.evaluate(`${viewer}.focus()`);
				await pressKey(app, "Delete", 46);
				await app.until(deleteDialog);
				await pressKey(app, "Escape", 27);
				await app.until(
					`!${deleteDialog} && document.activeElement===${viewer}`,
				);
				await app.evaluate(`${button("상세 닫기")}.click()`);
				await app.until(
					`document.activeElement?.value===${JSON.stringify(retained.id)}`,
				);
			}
			const fit = await app.evaluate(`(() => {
				const img = ${row(retained)}.querySelector('img');
				return {
					card: ${row(retained)}.closest('li').getBoundingClientRect().height,
					frame: img.parentElement.getBoundingClientRect().height,
					fit: getComputedStyle(img).objectFit,
				};
			})()`);
			assert.equal(fit.card, 168);
			assert(fit.frame >= 166 && fit.frame <= fit.card);
			assert.equal(fit.fit, "cover");
			const thumbToggle =
				"document.querySelector('.reading-controls [role=switch]')";
			await app.evaluate(`${thumbToggle}.click()`);
			await app.until(
				`${row(retained)}?.closest('li').getBoundingClientRect().height===120 && !${row(retained)}.querySelector('img')`,
			);
			await app.evaluate(`${thumbToggle}.click()`);
			await app.until(`${row(retained)}?.querySelector('img')?.naturalWidth>0`);
		}

		await scrollLibrary(app, 6);
		const expiring = file(7);
		await select(expiring, true);
		await pressKey(app, "Delete", 46);
		await confirm("휴지통으로 이동");
		await app.until(storedCount(45));
		await app.until(
			"document.activeElement.matches('.catalog-card-list .book-row')",
		);
		await app.stop();
		const expiry = receipt(expiring);
		assert(fs.existsSync(staged(expiry)));
		db.prepare(
			"UPDATE stored_archive_trash SET expires_at=0 WHERE file_id=?",
		).run(expiring.id);
		app = await openDesktop(directory, "stored-trash-expiry");
		await navigate(app, "장서", "휴지통");
		await app.until(
			"document.querySelector('.stored-trash').textContent.includes('휴지통이 비어 있습니다')",
		);
		assert.equal(state(expiring), "deleted");
		assert(!fs.existsSync(staged(expiry)));
		assert.equal(hash(retained.current_path), retainedHash);
		assert.equal(state(newBook), "available");
		return {
			storedOnly: true,
			gridLayouts: [375, 768, 1440],
			gridExplicitActions: true,
			gridDetailKeepsPositionAndFocus: true,
			moveKeptPositionAndCover: true,
			reloadKeptPositionAndSelection: true,
			restoredIdentityAndOriginalPath: true,
			restoreConflictPreservedBothFiles: true,
			manualAndTimedPurge: true,
			recentAndRecommendation: true,
			cardSizes: [168, 120],
			layouts: [375, 768, 1440],
		};
	} finally {
		db.close();
		await app.stop();
	}
}

async function personalPaginationFlow() {
	const profile = fixtureProfile("personal-page-legacy");
	const directory = path.join(scratch, "personal-page-data");
	const call = async (args) =>
		JSON.parse(
			(
				await execute(cli, [...args, "--data-dir", directory], {
					windowsHide: true,
				})
			).stdout,
		);
	const preview = await call(["import-legacy", "preview", profile]);
	await call(["import-legacy", "apply", preview.importId]);
	const db = new DatabaseSync(path.join(directory, "catalog.sqlite"));
	db.exec(
		"UPDATE files SET collection='store' WHERE collection='new'; INSERT INTO work_favorites SELECT id FROM works ORDER BY id LIMIT 51",
	);
	const instance = await openDesktop(directory, "personal-pagination");
	await navigate(instance, "장서");
	try {
		await instance.until("document.querySelector('.book-row')");
		await instance.evaluate(
			"Array.from(document.querySelectorAll('.page-tabs [role=tab]')).find(b=>b.getAttribute('aria-label')==='즐겨찾기').click()",
		);
		await instance.until(
			"document.querySelector('.library-browser')?.getAttribute('aria-busy')==='false'&&document.querySelector('.library-browser').dataset.total==='51'",
		);
		await scrollLibrary(instance, 50);
		await instance.evaluate(`${catalogRow(50)}.click()`);
		const favorite = button("작품 즐겨찾기", ".book-detail button");
		await instance.until(`${favorite}?.getAttribute('aria-pressed')==='true'`);
		await instance.evaluate(`${favorite}.click()`);
		await instance.until(
			catalogReady +
				" && document.querySelector('.library-browser').dataset.total==='50'",
		);
		assert(
			await instance.evaluate(
				"!document.querySelector('.library-browser .pagination')",
			),
		);
		assert(
			await instance.evaluate(
				"document.querySelectorAll('.book-row').length < 20",
			),
		);
		return { appendedLastFavoriteAndClampedAfterRemoval: true };
	} finally {
		db.close();
		await instance.stop();
	}
}

async function personalFlow() {
	const profile = fixtureProfile("personal-legacy");
	const books = path.join(profile, "books");
	await execute(
		"python",
		[
			"-c",
			`from pathlib import Path
from zipfile import ZipFile
import sys
for path in Path(sys.argv[1]).glob('*.zip'):
    with ZipFile(path, 'a') as book:
        page = book.read('page001.png')
        for index in range(2, 6):
            book.writestr(f'page{index:03d}.png', page)`,
			books,
		],
		{ windowsHide: true },
	);
	const source = new DatabaseSync(path.join(profile, "crawler.sqlite"));
	const stamp = source.prepare(
		"UPDATE managed_library_files SET stamp=? WHERE path=?",
	);
	for (const name of fs.readdirSync(books)) {
		const archive = path.join(books, name);
		const s = fs.statSync(archive, { bigint: true });
		stamp.run([s.dev, s.ino, s.size, s.mtimeNs, s.ctimeNs].join(":"), archive);
	}
	source.close();
	const directory = path.join(scratch, "personal-data");
	const call = async (args) =>
		JSON.parse(
			(
				await execute(cli, [...args, "--data-dir", directory], {
					windowsHide: true,
				})
			).stdout,
		);
	const preview = await call(["import-legacy", "preview", profile]);
	await call(["import-legacy", "apply", preview.importId]);
	const db = new DatabaseSync(path.join(directory, "catalog.sqlite"));
	const files = db
		.prepare("SELECT id,current_path FROM files ORDER BY id")
		.all();
	const before = files.map((f) => hash(f.current_path));
	let instance = await openDesktop(directory, "personal");
	await navigate(instance, "장서");
	const click = async (label, scope = "") => {
		const e = button(label, `${scope} button`);
		await instance.until(
			`Boolean(${e})&&!${e}.matches(':disabled,[aria-disabled="true"]')`,
		);
		await instance.evaluate(`${e}.click()`);
	};
	try {
		await instance.until("document.querySelector('.book-row')");
		await instance.evaluate("document.querySelector('.book-row').click()");
		await click("작품 즐겨찾기", ".book-detail");
		await instance.until(
			"document.querySelector('.book-detail .personal-controls button[aria-pressed]')?.getAttribute('aria-pressed')==='true'",
		);
		const starred = db
			.prepare("SELECT work_id FROM work_favorites")
			.get().work_id;
		const follow = `document.querySelector('.book-detail button[aria-label^="관심 작가 지정:"]')`;
		await instance.until(
			`Boolean(${follow})&&!${follow}.matches(':disabled,[aria-disabled="true"]')`,
		);
		await instance.evaluate(`${follow}.click()`);
		await click("작가/서클", ".page-tabs");
		await instance.until(
			"document.querySelector('.creator-profile h2')?.textContent==='테스트 작가' && document.querySelector('.creator-follow')?.getAttribute('aria-pressed')==='true'",
		);
		await click("전체", ".page-tabs");
		await instance.until("document.querySelector('.book-row')");
		await instance.evaluate(
			"Array.from(document.querySelectorAll('.page-tabs [role=tab]')).find(b=>b.getAttribute('aria-label')==='즐겨찾기').click()",
		);
		await instance.until(
			"document.querySelector('.library-browser')?.getAttribute('aria-busy')==='false'&&document.querySelector('.library-browser').dataset.total==='1'",
		);
		assert.equal((await call(["list", "--favorites"])).total, 1);
		await instance.evaluate(
			"Array.from(document.querySelectorAll('.page-tabs [role=tab]')).find(b=>b.getAttribute('aria-label')==='즐겨찾기').click()",
		);
		await click("작가/서클", ".page-tabs");
		await instance.until(
			"document.querySelector('.creator-profile h2')?.textContent==='테스트 작가' && document.querySelector('.creator-profile p b')?.textContent==='48개' && document.querySelectorAll('.creator-section').length===2 && Boolean(document.querySelector('.creator-book-link,.creator-series-cards button'))",
		);
		await click("작가 등록 작품 보기");
		await instance.until(
			"document.querySelector('.library-browser')?.getAttribute('aria-busy')==='false'&&document.querySelector('.library-browser').dataset.total==='48'",
		);
		assert.equal(
			db.prepare("SELECT count(*) n FROM review_history").get().n,
			0,
		);

		const history = db
			.prepare(
				"SELECT id,current_path FROM files WHERE collection='store' ORDER BY current_path LIMIT 1",
			)
			.get();
		db.prepare(
			"INSERT INTO file_reviews(file_id,decision,version) VALUES(?,'discard',1)",
		).run(history.id);
		db.prepare(
			"INSERT INTO review_history(file_id,version,decision) VALUES(?,1,'discard')",
		).run(history.id);
		await navigate(instance, "랜덤 재검토");
		const randomReady =
			"document.querySelector('.random-book') && document.querySelector('.random-review').getAttribute('aria-busy')==='false'";
		await instance.until(randomReady);
		const first = await instance.evaluate(
			"document.querySelector('.random-book').dataset.fileId",
		);
		const progress = db.prepare(
			"SELECT p.presentations,p.reviewed_at FROM random_review_progress p JOIN editions e ON e.work_id=p.work_id JOIN files f ON f.edition_id=e.id WHERE f.id=?",
		);
		assert.notEqual(first, history.id);
		assert.equal(progress.get(first).presentations, 1);
		assert(
			await instance.evaluate(
				"document.querySelector('.random-pending-count').textContent.includes('47개')",
			),
		);
		assert(
			!(await instance.evaluate(
				"Array.from(document.querySelectorAll('.random-toolbar button')).some(button=>button.textContent.includes('회차'))",
			)),
		);
		await instance.until(
			"document.querySelectorAll('.random-sample img').length===3 && Array.from(document.querySelectorAll('.random-media img')).every(image=>image.complete && image.naturalWidth>0) && document.querySelectorAll('.random-score-heading strong').length===2 && Array.from(document.querySelectorAll('.random-score-heading strong')).every(value=>value.textContent.endsWith('점'))",
		);
		const originalSample = await instance.evaluate(
			"document.querySelector('.random-scene img').src",
		);
		await instance.evaluate("document.querySelector('.random-sample').click()");
		assert.notEqual(
			await instance.evaluate(
				"document.querySelector('.random-scene img').src",
			),
			originalSample,
		);
		assert.equal(
			await instance.evaluate(
				"document.querySelectorAll('.random-book .library-work-actions button').length",
			),
			5,
		);
		await instance.evaluate(
			"document.querySelector('.random-work-title').focus()",
		);
		await pressKey(instance, "Delete", 46);
		await instance.until(
			"document.querySelector('.archive-delete-dialog[open]')",
		);
		await pressKey(instance, "ArrowRight", 39);
		await instance.until(
			"document.activeElement.innerText.trim()==='휴지통으로 이동' && document.activeElement.closest('dialog[open]')",
		);
		await pressKey(instance, "Enter", 13);
		await instance.until(
			`${randomReady} && document.querySelector('.random-book').dataset.fileId!==${JSON.stringify(first)} && document.activeElement.matches('.random-work-title')`,
		);
		const second = await instance.evaluate(
			"document.querySelector('.random-book').dataset.fileId",
		);
		assert.equal(progress.get(second).presentations, 1);
		assert.equal(
			db.prepare("SELECT file_state FROM files WHERE id=?").get(first)
				.file_state,
			"trashed",
		);

		await navigate(instance, "장서", "휴지통");
		await instance.until(
			`document.querySelector('.trash-title[data-file-id="${first}"]')`,
		);
		await click("복원", ".stored-trash");
		await instance.until(
			"document.querySelector('.stored-trash').textContent.includes('휴지통이 비어 있습니다')",
		);
		await navigate(instance, "랜덤 재검토");
		await instance.until(
			`${randomReady} && document.querySelector('.random-book').dataset.fileId===${JSON.stringify(second)}`,
		);
		assert.equal(progress.get(second).presentations, 1);
		const reviewed = await switchRandomWork(instance);
		assert.notEqual(reviewed, first);
		assert.equal(progress.get(reviewed).presentations, 1);
		assert.equal(progress.get(reviewed).reviewed_at, null);
		await click("검토 완료", ".random-toolbar");
		await instance.until(
			`${randomReady} && document.querySelector('.random-book').dataset.fileId!==${JSON.stringify(reviewed)}`,
		);
		assert(progress.get(reviewed).reviewed_at);
		assert.equal(progress.get(second).reviewed_at, null);
		await instance.until(
			"document.querySelector('.random-scene img')?.naturalWidth>0 && document.querySelector('.random-cover img')?.naturalWidth>0 && Array.from(document.querySelectorAll('.random-score-heading strong')).every(value=>value.textContent.endsWith('점'))",
		);
		assert.equal(
			db.prepare("SELECT count(*) n FROM review_history").get().n,
			1,
		);

		for (const width of [375, 768, 1440]) {
			await instance.rpc("Emulation.setDeviceMetricsOverride", {
				width,
				height: 950,
				deviceScaleFactor: 1,
				mobile: false,
			});
			assert(
				await instance.evaluate(
					"document.documentElement.scrollWidth<=window.innerWidth",
				),
				`personal layout overflow ${width}`,
			);
			await instance.evaluate(
				"document.querySelector('.random-review').scrollIntoView({block:'start'})",
			);
			const shot = await instance.rpc("Page.captureScreenshot", {
				format: "png",
			});
			fs.writeFileSync(
				path.join(area, `personal-${width}.png`),
				Buffer.from(shot.data, "base64"),
			);
		}
		await instance.stop();
		const backup = await call(["backup"]);
		const starredFile = db
			.prepare(
				"SELECT f.id FROM files f JOIN editions e ON e.id=f.edition_id WHERE e.work_id=?",
			)
			.get(starred).id;
		await call(["personal", "favorite", starredFile, "off"]);
		await call(["personal", "follow", "테스트 작가", "off"]);
		const recovery = await call([
			"recovery",
			"preview",
			backup.path,
			path.join(profile, "books"),
		]);
		const restored = await call([
			"recovery",
			"apply",
			recovery.id,
			"--approve",
		]);
		assert.equal(restored.state, "applied");
		assert.equal((await call(["list", "--favorites"])).total, 1);
		assert.equal((await call(["personal", "artists"])).length, 1);
		instance = await openDesktop(directory, "personal-restart");
		await navigate(instance, "랜덤 재검토");
		await instance.until(randomReady);
		const restarted = await instance.evaluate(
			"document.querySelector('.random-book').dataset.fileId",
		);
		assert(![first, second, reviewed, history.id].includes(restarted));
		assert.equal(progress.get(restarted).presentations, 1);
		assert(progress.get(reviewed).reviewed_at);
		await navigate(instance, "장서");
		await click("작가/서클", ".page-tabs");
		await instance.until(
			"document.querySelector('.creator-profile h2')?.textContent==='테스트 작가' && document.querySelector('.creator-follow')?.getAttribute('aria-pressed')==='true'",
		);
		await click("전체", ".page-tabs");
		await instance.until("document.querySelector('.book-row')");
		assert.equal((await call(["list", "--favorites"])).total, 1);
		assert.equal((await call(["personal", "artists"]))[0].name, "테스트 작가");
		assert.equal(
			db
				.prepare("SELECT decision FROM file_reviews WHERE file_id=?")
				.get(history.id).decision,
			"discard",
		);
		await instance.until("document.querySelector('.book-row')");
		await instance.evaluate(
			"Array.from(document.querySelectorAll('.page-tabs [role=tab]')).find(b=>b.getAttribute('aria-label')==='즐겨찾기').click()",
		);
		await instance.until(
			"document.querySelector('.library-browser')?.getAttribute('aria-busy')==='false'&&document.querySelector('.library-browser').dataset.total==='1'",
		);
		await instance.evaluate("document.querySelector('.book-row').click()");
		const repeat = await call(["import-legacy", "preview", profile]);
		await call(["import-legacy", "apply", repeat.importId]);
		assert.equal((await call(["personal", "artists"])).length, 1);
		assert.equal(
			db
				.prepare("SELECT decision FROM file_reviews WHERE file_id=?")
				.get(history.id).decision,
			"discard",
		);
		assert.equal((await call(["list", "--favorites"])).total, 1);
		await click("작품 즐겨찾기", ".book-detail");
		await instance.until(
			"document.querySelector('.library-browser')?.getAttribute('aria-busy')==='false'&&document.querySelector('.library-browser').dataset.total==='0'",
		);
		assert.equal(
			db.prepare("SELECT count(*) n FROM work_favorites").get().n,
			0,
		);
		assert.deepEqual(
			files.map((f) => hash(f.current_path)),
			before,
			"personal actions never mutate archives",
		);

		return {
			favoriteAndUnfavorite: true,
			followedArtistNavigation: true,
			randomEligibleWorks: 47,
			skipWithoutJudgment: true,
			presentationsAndCompletionSurviveRestart: true,
			archivePagePreviews: true,
			randomWorkReplacedTogether: true,
			trashAdvancedAndPreservedPresentations: true,
			restoredArchive: true,
			restart: true,
			reimportPreserves: true,
			restoredPersonalMarks: true,
			historicJudgmentPreserved: true,
			layouts: [375, 768, 1440],
			archivesUnchanged: files.length,
			starred,
		};
	} finally {
		db.close();
		await instance.stop();
	}
}

async function realPersonalFlow(directory) {
	assert(
		["real-data", "real-data-cold"].some(
			(name) =>
				path.resolve(directory) ===
				path.resolve(
					root,
					"../.superpowers/sdd/2026-11-18-personal-shelves",
					name,
				),
		),
		"only this task's real copy",
	);
	await cliStatus(directory);

	const db = new DatabaseSync(path.join(directory, "catalog.sqlite"));
	const instance = await openDesktop(directory, "personal-real-copy");
	await navigate(instance, "장서");
	const history = db.prepare("SELECT count(*) n FROM review_history").get().n;
	try {
		await instance.until(
			"document.querySelector('.library-browser')?.getAttribute('aria-busy')==='false'&&document.querySelector('.book-row')",
		);
		const files = Number(
			await instance.evaluate(
				"document.querySelector('.library-browser').dataset.total",
			),
		);
		const selectedAt = Date.now();
		await instance.evaluate("document.querySelector('.book-row').click()");
		await instance.until(
			`Boolean(${button("작품 즐겨찾기")})&&!${button("작품 즐겨찾기")}.matches(':disabled,[aria-disabled="true"]')`,
		);
		const coldDetailMs = Date.now() - selectedAt;
		let t = Date.now();
		await instance.evaluate(`${button("작품 즐겨찾기")}.click()`);
		await instance.until(
			"document.querySelector('.book-detail .personal-controls button[aria-pressed]')?.getAttribute('aria-pressed')==='true'&&document.querySelector('.library-browser')?.getAttribute('aria-busy')==='false'",
		);
		const favoriteMs = Date.now() - t;
		t = Date.now();
		await instance.evaluate(
			"Array.from(document.querySelectorAll('.page-tabs [role=tab]')).find(b=>b.getAttribute('aria-label')==='즐겨찾기').click()",
		);
		await instance.until(
			"document.querySelector('.library-browser')?.getAttribute('aria-busy')==='false'&&document.querySelector('.library-browser').dataset.total==='1'",
		);
		const filterMs = Date.now() - t;
		t = Date.now();
		await navigate(instance, "랜덤 재검토");
		await instance.until(
			"document.querySelector('.random-book')&&document.querySelector('.random-review')?.getAttribute('aria-busy')==='false'",
		);
		const randomMs = Date.now() - t;
		assert.equal(
			db.prepare("SELECT count(*) n FROM review_history").get().n,
			history,
		);
		assert.equal(
			db.prepare("SELECT count(*) n FROM work_favorites").get().n,
			1,
		);
		assert.equal(
			db.prepare("SELECT count(*) n FROM curation_books").get().n,
			0,
			"interest and random view must not build candidates",
		);
		return {
			files,
			coldDetailMs,
			candidatesBuilt: 0,
			favoriteMs,
			filterMs,
			randomMs,
			noAutomaticJudgment: true,
			ownCopyOnly: true,
		};
	} finally {
		db.close();
		await instance.stop();
	}
}

const result = {
	scope:
		"Built Tauri window -> normal command -> shared core -> real SQLite -> DOM; CLI/restart and visible error/retry, not full library workflows",
	desktopSha256: hash(binary),
	cliSha256: hash(cli),
};
let app;
try {
	// A GUI executable can be the direct Windows shortcut target.
	const image = fs.readFileSync(binary);
	const peHeader = image.readUInt32LE(0x3c);
	assert.equal(image.toString("ascii", peHeader, peHeader + 4), "PE\0\0");
	const subsystem = image.readUInt16LE(peHeader + 24 + 68);
	assert.equal(
		subsystem,
		2,
		"the desktop executable must use the Windows GUI subsystem",
	);
	result.windowsGuiSubsystem = true;
	result.lockedStartup = await catalogStartupWhileLocked();
	result.catalogCards = await catalogActionsFlow();
	result.personalPagination = await personalPaginationFlow();
	result.personal = await personalFlow();
	if (process.env.ROSEMARY_PERSONAL_REAL_DATA)
		result.realPersonal = await realPersonalFlow(
			process.env.ROSEMARY_PERSONAL_REAL_DATA,
		);
	if (!process.env.ROSEMARY_PERSONAL_ONLY) {
		result.screening = await screeningFlow();
		if (process.env.ROSEMARY_READING_REAL_DATA)
			result.realReading = await realReadingFlow(
				process.env.ROSEMARY_READING_REAL_DATA,
			);
		const directory = path.join(scratch, "data");
		const concurrent = await Promise.all(
			Array.from({ length: 6 }, () => cliStatus(directory)),
		);
		assert.equal(new Set(concurrent.map((item) => item.catalogId)).size, 1);
		result.concurrentCliProcesses = 6;
		result.initial = concurrent[0];
		app = await openDesktop(directory, "normal");
		assert(
			await app.evaluate(
				`Boolean(${button("경로 설정", ".intake-panel button")}) && !Boolean(${button("기존 장서 가져오기")})`,
			),
			"An empty profile offers the path settings from the intake page",
		);
		assert.deepEqual(
			await app.evaluate("document.querySelector('.header-count').textContent"),
			"0개 파일",
		);
		await navigate(app, "설정", "경로");
		assert.equal(
			await app.evaluate(
				"document.querySelector('.storage-info code').textContent",
			),
			path.join(directory, "catalog.sqlite"),
		);
		await app.evaluate(
			"Array.from(document.querySelectorAll('button')).find(b=>b.textContent==='새로고침').click()",
		);
		await app.until(
			"document.querySelector('.workspace-shell[data-ready=true]') && document.querySelector('.workspace-content')?.getAttribute('aria-busy')==='false'",
		);
		const screen = await app.rpc("Page.captureScreenshot", { format: "png" });
		fs.writeFileSync(
			path.join(area, "desktop.png"),
			Buffer.from(screen.data, "base64"),
		);
		result.viewportChecks = [];
		for (const width of [375, 768, 1440]) {
			await app.rpc("Emulation.setDeviceMetricsOverride", {
				width,
				height: 900,
				deviceScaleFactor: 1,
				mobile: false,
			});
			const layout = await app.evaluate(
				"({width:innerWidth,scrollWidth:document.documentElement.scrollWidth})",
			);
			assert(layout.scrollWidth <= layout.width);
			result.viewportChecks.push(layout);
		}
		await app.stop();
		app = null;
		app = await openDesktop(directory, "restart");
		await app.until(
			"document.querySelector('.workspace-shell[data-ready=true]')",
		);
		await app.stop();
		app = null;
		assert.deepEqual(await cliStatus(directory), result.initial);
		const db = new DatabaseSync(path.join(directory, "catalog.sqlite"), {
			readOnly: true,
		});
		assert.equal(
			db.prepare("SELECT catalog_id FROM catalog_meta").get().catalog_id,
			result.initial.catalogId,
		);
		assert.equal(
			db.prepare("PRAGMA integrity_check").get().integrity_check,
			"ok",
		);
		db.close();
		result.sqliteReadbackAndRestart = true;
		const foreignDirectory = path.join(scratch, "foreign");
		fs.mkdirSync(foreignDirectory);
		const foreignPath = path.join(foreignDirectory, "catalog.sqlite");
		const foreign = new DatabaseSync(foreignPath);
		foreign.exec(
			"CREATE TABLE private_data(value TEXT); INSERT INTO private_data VALUES('preserve')",
		);
		foreign.close();
		const originalHash = hash(foreignPath);
		app = await openDesktop(foreignDirectory, "foreign");
		assert(
			(
				await app.evaluate("document.querySelector('[role=alert]').textContent")
			).includes("새 Rosemary 카탈로그가 아닌"),
		);
		assert.equal(hash(foreignPath), originalHash);
		const preserved = path.join(foreignDirectory, "legacy-preserved.sqlite");
		assert(path.relative(scratch, preserved).startsWith(`foreign${path.sep}`));
		fs.renameSync(foreignPath, preserved);
		await app.evaluate(
			"Array.from(document.querySelectorAll('button')).find(b=>b.textContent==='새로고침').click()",
		);
		await app.until(
			"document.querySelector('.workspace-shell[data-ready=true]')",
		);
		assert.equal(hash(preserved), originalHash);
		result.foreignDatabasePreserved = true;
		result.errorAndRetryVisible = true;
		await app.stop();
		app = null;
		const fixture = fixtureProfile();
		const fixtureData = path.join(scratch, "library-data");
		result.library = await libraryFlow(fixtureData, fixture);
		app = await openDesktop(fixtureData, "library-restart");
		await navigate(app, "장서");
		await app.until(
			"document.querySelector('.library-browser')?.getAttribute('aria-busy')==='false' && Number(document.querySelector('.library-browser').dataset.total)===48",
		);
		await app.stop();
		app = null;
		result.library.restartRetained = true;
		result.review = await reviewFlow(fixtureData);
		app = await openDesktop(fixtureData, "review-restart");
		await navigate(app, "장서");
		await app.until("document.querySelector('.book-row')");
		await inputValue(app, 'input[aria-label="장서 검색"]', "검증 도서 A000X");
		await app.until(
			"document.querySelector('.library-browser')?.getAttribute('aria-busy')==='false' && document.querySelector('.library-browser')?.dataset.total==='1'",
		);
		await app.evaluate("document.querySelector('.book-row').click()");
		await app.until(
			"document.querySelector('.book-detail h2')?.textContent==='검증 도서 A000X'",
		);
		await app.evaluate(
			"document.querySelector('.review-file-info summary').click()",
		);
		assert(
			await app.evaluate(
				"document.querySelector('.detail-path').textContent.includes('review-store')",
			),
		);
		await openEarlierRetention(app);
		await app.until(
			"document.querySelector('.retention-panel h2')?.textContent.includes('보관 대기 0개')",
		);
		await app.stop();
		app = null;
		result.review.restartRetained = true;
		result.mixedReview = await mixedReviewFlow(fixtureData);
		result.recovery = await recoveryFlow(fixtureData, fixture);
		app = await openDesktop(fixtureData, "recovery-restart");
		await navigate(app, "장서");
		await app.until("document.querySelector('.book-row')");
		const restored = JSON.parse(
			(
				await execute(
					cli,
					["show", result.recovery.fileId, "--data-dir", fixtureData],
					{ windowsHide: true },
				)
			).stdout,
		);
		assert.equal(restored.path, result.recovery.path);
		await app.stop();
		app = null;
		result.recovery.restartRetained = true;
		result.intake = await intakeFlow(
			path.join(scratch, "intake-reload-data"),
			fixture,
		);
		result.downloadSound = await downloadSoundFlow();
		result.intakeWorkspace = await intakeWorkspaceFlow();
		result.curation = await curationFlow(fixtureData);
		app = await openDesktop(fixtureData, "curation-restart");
		await navigate(app, "장서");
		await navigate(app, "작품 정리");
		await app.until(
			"document.querySelector('.quick-curation-content')?.getAttribute('aria-busy')==='false'",
		);
		const persisted = new DatabaseSync(
			path.join(fixtureData, "catalog.sqlite"),
			{
				readOnly: true,
			},
		);
		assert.equal(
			persisted
				.prepare("SELECT state FROM curation_relations WHERE id=?")
				.get(result.curation.relation).state,
			"accepted",
		);
		assert.equal(
			persisted
				.prepare("SELECT count(*) n FROM book_series WHERE name='시리즈 검증'")
				.get().n,
			1,
		);
		persisted.close();
		await app.stop();
		app = null;
		result.curation.restartRetained = true;
		if (process.env.ROSEMARY_CURATION_REAL_DATA)
			result.realCuration = await realCurationFlow(
				process.env.ROSEMARY_CURATION_REAL_DATA,
			);
		if (process.env.ROSEMARY_INTAKE_LIVE_DATA)
			result.intakeLive = await liveIntakeFlow(
				process.env.ROSEMARY_INTAKE_LIVE_DATA,
			);
		if (process.env.ROSEMARY_INTAKE_ENGINE_DATA)
			result.completedEngine = await completedEngineFlow(
				process.env.ROSEMARY_INTAKE_ENGINE_DATA,
			);
		if (process.argv.includes("--recovery-real-copy"))
			result.realRecoveryCopy = await realRecoveryCopyFlow();
		if (process.argv.includes("--real-library")) {
			const directory = path.join(
				process.env.LOCALAPPDATA,
				"io.github.rlatmfrl24.rosemary.next",
			);
			result.realLibrary = await libraryFlow(
				directory,
				path.join(process.env.APPDATA, "rosemary-app"),
				true,
			);
			app = await openDesktop(directory, "real-restart");
			await navigate(app, "장서");
			await app.until(
				`document.querySelector('.library-browser')?.getAttribute('aria-busy')==='false' && Number(document.querySelector('.library-browser').dataset.total)===${result.realLibrary.stored}`,
			);
			await app.stop();
			app = null;
			result.realLibrary.restartRetained = true;
		}
	}
	result.verdict = "PASS";
} catch (error) {
	result.verdict = "FAIL";
	result.error = error.stack ?? String(error);
	process.exitCode = 1;
} finally {
	if (app) await app.stop();
	fs.writeFileSync(
		path.join(area, "result.json"),
		JSON.stringify(result, null, 2),
	);
	console.log(
		JSON.stringify({
			evidence: area,
			verdict: result.verdict,
			error: result.error,
			fixtureFiles: result.library?.files,
			realFiles: result.realLibrary?.files,
		}),
	);
}
