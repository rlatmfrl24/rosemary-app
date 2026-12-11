import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import {
	area,
	binary,
	button,
	cliStatus,
	hash,
	navigate,
	openDesktop,
	scratch,
} from "./desktop-driver.mjs";

const directory = path.join(scratch, "intake-launch");
await cliStatus(directory);
const db = new DatabaseSync(path.join(directory, "catalog.sqlite"));
const settings = {
	cursorUrl: "https://e-hentai.org/g/100/aaaaaaaaaa/",
	downloadRoot: directory,
	downloaderDir: directory,
	preferred: [],
	excluded: [],
	autoStart: false,
};
db.prepare("INSERT INTO app_settings(key,value) VALUES('intake',?)").run(
	JSON.stringify(settings),
);

const app = await openDesktop(directory, "intake-launch-confirmation");
const alert = "dialog[open][role=alertdialog]";
const ready = `${button("수집 시작", ".intake-toolbar button")}?.matches(':enabled:not([aria-disabled=true])')`;
const marker = () =>
	db.prepare("SELECT value FROM app_settings WHERE key='intake_cycle'").get()
		?.value;
async function evaluateAsync(expression) {
	const evaluated = await app.rpc("Runtime.evaluate", {
		expression,
		awaitPromise: true,
		returnByValue: true,
	});
	assert(
		!evaluated.exceptionDetails,
		JSON.stringify(evaluated.exceptionDetails),
	);
	return evaluated.result.value;
}
async function click(label, scope = ".intake-toolbar button") {
	const target = button(label, scope);
	await app.until(
		`Boolean(${target}) && !${target}.matches(':disabled,[aria-disabled=true]')`,
	);
	await app.evaluate(
		`(() => {const button=${target}; button.focus(); button.click()})()`,
	);
}
async function calls() {
	return app.evaluate("window.intakeLaunchTest.calls");
}
async function testMode(mode) {
	await app.evaluate(
		`Object.assign(window.intakeLaunchTest,{mode:${JSON.stringify(mode)},calls:[]})`,
	);
}
async function assertCalls(expected) {
	assert.deepEqual(await calls(), expected);
}
const begin = (cycle) => ["begin", cycle];
const prepare = (allowLaunch) => ["prepare", allowLaunch];
const start = ["start"];
const finish = ["finish"];

try {
	await app.until(ready);
	const current = await evaluateAsync(
		"window.__TAURI_INTERNALS__.invoke('intake_status',{offset:0})",
	);
	const complete = {
		...current,
		run: {
			id: "intake-simulation",
			stopUrl: settings.cursorUrl,
			state: "complete",
			headUrl: null,
			nextCursor: null,
			pages: 1,
			error: null,
		},
	};
	// Drive absence and launch outcomes without stopping the user's downloader or doing a live crawl.
	await app.evaluate(`(() => {
		const original = window.fetch.bind(window);
		const backend = window.intakeLaunchTest = {mode:"closed",calls:[]};
		const response = (value, kind = "ok") => Promise.resolve(new Response(JSON.stringify(value), {
			headers: {"Content-Type":"application/json","Tauri-Response":kind}
		}));
		window.fetch = (input, options) => {
			const url = new URL(input, location.href);
			if (url.hostname !== "ipc.localhost") return original(input, options);
			if (url.pathname === "/intake_begin_work") {
				backend.calls.push(["begin", JSON.parse(options.body).cycle]);
			}
			if (url.pathname === "/intake_prepare_collection") {
				const {allowLaunch} = JSON.parse(options.body);
				backend.calls.push(["prepare", allowLaunch]);
				if (backend.mode === "waiting") return new Promise(resolve => {
					backend.finishProbe = () => resolve(response(null));
				});
				if (backend.mode === "apiError") return response("Hitomi Downloader API에 연결하지 못했습니다.", "error");
				if (backend.mode === "launchError" && allowLaunch) return response("Hitomi Downloader 실행 파일이 있는 설치 폴더를 지정해주세요.", "error");
				return response(!allowLaunch && backend.mode !== "ready" ? null : ${JSON.stringify(current)});
			}
			if (url.pathname === "/intake_step") {
				const {action} = JSON.parse(options.body);
				backend.calls.push([action]);
				if (action === "start") return response(${JSON.stringify(complete)});
				if (action !== "finish") return response("Unexpected test action " + action, "error");
			}
			return original(input, options);
		};
	})()`);
	await click("수집 시작");
	await app.until(
		`document.querySelector('${alert}')?.textContent.includes('다운로더를 실행할까요?')`,
	);
	assert.equal(
		await app.evaluate("document.activeElement?.textContent.trim()"),
		"취소",
	);
	await assertCalls([begin(false), prepare(false)]);
	assert.equal(marker(), undefined);
	for (const width of [375, 1440]) {
		await app.rpc("Emulation.setDeviceMetricsOverride", {
			width,
			height: 800,
			deviceScaleFactor: 1,
			mobile: false,
		});
		await app.until(`innerWidth === ${width}`);
		assert(
			await app.evaluate(
				`(() => {const {left,right,top,bottom}=document.querySelector('${alert}').getBoundingClientRect(); return left>=0 && right<=innerWidth && top>=0 && bottom<=innerHeight})()`,
			),
		);
		const screenshot = await app.rpc("Page.captureScreenshot", {
			format: "png",
		});
		fs.writeFileSync(
			path.join(area, `intake-launch-confirmation-${width}.png`),
			Buffer.from(screenshot.data, "base64"),
		);
	}
	await click("취소", `${alert} button`);
	await app.until(`!document.querySelector('${alert}') && ${ready}`);
	await assertCalls([begin(false), prepare(false)]);
	assert.equal(marker(), undefined);
	assert.equal(db.prepare("SELECT count(*) n FROM intake_runs").get().n, 0);

	await testMode("waiting");
	await click("수집 시작");
	await app.until('typeof window.intakeLaunchTest.finishProbe === "function"');
	await navigate(app, "장서");
	await app.evaluate("window.intakeLaunchTest.finishProbe()");
	await navigate(app, "수집·다운로드");
	await app.until(
		`document.querySelector('${alert}')?.textContent.includes('다운로더를 실행할까요?')`,
	);
	await assertCalls([begin(false), prepare(false)]);
	await click("취소", `${alert} button`);
	await app.until(`!document.querySelector('${alert}') && ${ready}`);
	assert.equal(marker(), undefined);

	await testMode("closed");
	await click("수집 시작");
	await click("다운로더 실행", `${alert} button`);
	await app.until(
		`!document.querySelector('${alert}') && ${ready} && window.intakeLaunchTest.calls.some(([action])=>action==='finish')`,
	);
	await assertCalls([
		begin(false),
		prepare(false),
		begin(true),
		prepare(true),
		start,
		finish,
	]);
	assert.equal(marker(), undefined);

	await testMode("ready");
	await click("수집 시작");
	await app.until(
		`${ready} && window.intakeLaunchTest.calls.some(([action])=>action==='finish')`,
	);
	assert.equal(
		await app.evaluate(`Boolean(document.querySelector('${alert}'))`),
		false,
	);
	await assertCalls([begin(false), prepare(false), start, finish]);

	await testMode("apiError");
	await click("수집 시작");
	await app.until(
		"document.querySelector('.intake-feedback')?.textContent.includes('API에 연결하지 못했습니다')",
	);
	assert.equal(
		await app.evaluate(`Boolean(document.querySelector('${alert}'))`),
		false,
	);
	await assertCalls([begin(false), prepare(false)]);

	await testMode("launchError");
	await click("수집 시작");
	await click("다운로더 실행", `${alert} button`);
	await app.until(
		"document.querySelector('.intake-feedback')?.textContent.includes('설치 폴더를 지정해주세요')",
	);
	await assertCalls([begin(false), prepare(false), begin(true), prepare(true)]);

	const resume = `${button("이어서", ".intake-toolbar button")}?.matches(':enabled:not([aria-disabled=true])')`;
	await app.until(resume);
	assert.equal(marker(), "preparing");
	await testMode("closed");
	await click("이어서");
	await click("취소", `${alert} button`);
	await app.until(`!document.querySelector('${alert}') && ${resume}`);
	await assertCalls([begin(false), prepare(false)]);
	assert.equal(marker(), "preparing");

	await testMode("ready");
	await click("이어서");
	await app.until(
		`${ready} && window.intakeLaunchTest.calls.some(([action])=>action==='finish')`,
	);
	assert.equal(marker(), undefined);
	await testMode("closed");
	await app.evaluate(`(() => {
		const observer = new MutationObserver(() => {
			const stop = ${button("중단", ".intake-toolbar button")};
			if (!stop) return;
			observer.disconnect();
			stop.click();
		});
		observer.observe(document.querySelector('.intake-toolbar'), {subtree:true, childList:true, characterData:true});
	})()`);
	await click("수집 시작");
	await app.until(resume);
	assert.equal(marker(), "preparing");
	assert.equal(
		await app.evaluate(`Boolean(document.querySelector('${alert}'))`),
		false,
	);
	assert(
		(await calls()).some(
			([action, cycle]) => action === "begin" && cycle === true,
		),
	);
	assert(!(await calls()).some(([action]) => action === "start"));

	const result = {
		verdict: "PASS",
		explicitStopRetainsResume: true,
		resumeAsksForLaunch: true,
		evidence: area,
		desktopSha256: hash(binary),
		promptSurvivesNavigation: true,
		noLaunchOrCollectionOnCancel: true,
		confirmationStartsDownloaderAndContinues: true,
		alreadyRunningBypassesPrompt: true,
		apiFailureDistinctFromStoppedProcess: true,
		launchFailureReported: true,
	};
	fs.writeFileSync(
		path.join(area, "intake-launch-result.json"),
		JSON.stringify(result),
	);
	console.log(JSON.stringify(result));
} finally {
	await app.stop();
	db.close();
}
