import assert from "node:assert/strict";
import { execFile, execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import fs from "node:fs";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import { promisify } from "node:util";

const root = path.resolve(import.meta.dirname, "..");
const verificationRoot = path.join(root, ".verification");
fs.mkdirSync(verificationRoot, { recursive: true });
const area = fs.mkdtempSync(
	path.join(verificationRoot, `runtime-${Date.now()}-${process.pid}-`),
);
const scratch = path.join(area, "scratch");
fs.mkdirSync(scratch);
const keepScratch = process.env.ROSEMARY_KEEP_VERIFICATION === "1";
const removeOptions = {
	recursive: true,
	force: true,
	maxRetries: 10,
	retryDelay: 100,
};

process.once("exit", () => {
	if (keepScratch) return;
	try {
		fs.rmSync(scratch, removeOptions);
		if (fs.readdirSync(area).length === 0) fs.rmdirSync(area);
	} catch (error) {
		console.error(
			"Unable to remove desktop verification data:",
			scratch,
			error,
		);
		process.exitCode = 1;
	}
});

const cargoOutput = path.resolve(
	root,
	process.env.CARGO_TARGET_DIR ?? "target",
	"debug",
);
const binary =
	process.env.ROSEMARY_SMOKE_BINARY ??
	path.join(cargoOutput, "rosemary-desktop.exe");
const cli = path.join(cargoOutput, "rosemary.exe");
const execute = promisify(execFile);
const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
// Enumerate the native window so observation and shutdown also work while hidden.
const desktopWindow = (pid, close = false) =>
	execFileSync(
		"powershell.exe",
		[
			"-NoProfile",
			"-NonInteractive",
			"-Command",
			`
Add-Type @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class RosemarySmokeWindow {
    delegate bool Visit(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumWindows(Visit visit, IntPtr data);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr window, StringBuilder title, int capacity);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr window, uint message, IntPtr wParam, IntPtr lParam);
    public static string Observe(uint process, bool close) {
        string state = "missing";
        EnumWindows((window, data) => {
            uint owner;
            GetWindowThreadProcessId(window, out owner);
            if (owner != process) return true;
            var title = new StringBuilder(32);
            GetWindowText(window, title, title.Capacity);
            if (title.ToString() != "Rosemary") return true;
            state = (IsWindowVisible(window) ? "visible" : "hidden") + " " +
                (GetForegroundWindow() == window ? "foreground" : "background");
            if (close) PostMessage(window, 0x0010, IntPtr.Zero, IntPtr.Zero);
            return false;
        }, IntPtr.Zero);
        return state;
    }
}
'@
[RosemarySmokeWindow]::Observe(${pid}, $${close})
`,
		],
		{ encoding: "utf8", windowsHide: true },
	).trim();
const hash = (file) =>
	createHash("sha256").update(fs.readFileSync(file)).digest("hex");
const cliStatus = async (directory) =>
	JSON.parse(
		(
			await execute(cli, ["status", "--data-dir", directory], {
				windowsHide: true,
			})
		).stdout,
	);

async function openDesktop(
	directory,
	label,
	{ executable = binary, args = [] } = {},
) {
	const webviewDirectory = fs.mkdtempSync(path.join(scratch, "webview-"));
	const child = spawn(executable, ["--background", ...args], {
		cwd: root,
		env: {
			...process.env,
			ROSEMARY_DATA_DIR: directory,
			WEBVIEW2_USER_DATA_FOLDER: webviewDirectory,
			WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:
				"--remote-debugging-port=0 --remote-debugging-address=127.0.0.1 --disable-features=CalculateNativeWinOcclusion",
		},
		stdio: ["ignore", "pipe", "pipe"],
		windowsHide: true,
	});
	const started = once(child, "spawn");
	const closed = new Promise((resolve) => child.once("close", resolve));
	for (const output of [child.stdout, child.stderr])
		output.on("data", (value) =>
			fs.appendFileSync(path.join(area, `${label}.log`), value),
		);
	let socket;
	const isRunning = () =>
		child.pid !== undefined &&
		child.exitCode === null &&
		child.signalCode === null;
	const closeDesktop = async () => {
		socket?.close();
		try {
			if (isRunning()) {
				desktopWindow(child.pid, true);
				await Promise.race([closed, delay(3000)]);
			}
		} finally {
			if (isRunning()) child.kill();
			await closed;
			await delay(500);
			if (!keepScratch) await fs.promises.rm(webviewDirectory, removeOptions);
		}
	};
	let stopping;
	const stop = () => {
		stopping ??= closeDesktop();
		return stopping;
	};
	try {
		await started;
		const portFile = path.join(
			webviewDirectory,
			"EBWebView",
			"DevToolsActivePort",
		);
		let port;
		let target;
		for (let i = 0; i < 200; i++) {
			assert.equal(child.exitCode, null, "Desktop exited before observation");
			try {
				// The owned profile records the port bound by WebView. No other
				// process can claim it between discovery and browser startup.
				port ||= Number(
					(await fs.promises.readFile(portFile, "utf8")).split(/\r?\n/, 1)[0],
				);
				if (port)
					target = (
						await (
							await fetch(`http://127.0.0.1:${port}/json/list`, {
								signal: AbortSignal.timeout(500),
							})
						).json()
					).find(
						(item) =>
							item.type === "page" && item.url.includes("tauri.localhost"),
					);
			} catch {}
			if (target) break;
			await delay(100);
		}
		assert(
			target?.webSocketDebuggerUrl,
			port
				? `Owned WebView did not publish an app page on port ${port}`
				: "Owned WebView did not publish its debugging port",
		);

		socket = new WebSocket(target.webSocketDebuggerUrl);
		await new Promise((resolve, reject) => {
			socket.addEventListener("open", resolve, { once: true });
			socket.addEventListener("error", reject, { once: true });
		});
		let sequence = 0;
		const pending = new Map();
		socket.addEventListener("message", (event) => {
			const message = JSON.parse(event.data);
			const item = pending.get(message.id);
			if (!item) return;
			pending.delete(message.id);
			clearTimeout(item.timer);
			if (message.error) item.reject(Error(JSON.stringify(message.error)));
			else item.resolve(message.result);
		});
		const rpc = (method, params = {}) =>
			new Promise((resolve, reject) => {
				const id = ++sequence;
				const timer = setTimeout(() => {
					pending.delete(id);
					reject(
						Error(`Observation timeout ${method}; childExit=${child.exitCode}`),
					);
				}, 20000);
				pending.set(id, { resolve, reject, timer });
				socket.send(JSON.stringify({ id, method, params }));
			});
		const evaluate = async (expression) => {
			const result = await rpc("Runtime.evaluate", {
				expression,
				returnByValue: true,
			});
			assert(!result.exceptionDetails, JSON.stringify(result.exceptionDetails));
			return result.result?.value;
		};
		const until = async (expression, attempts = 200) => {
			for (let i = 0; i < attempts; i++) {
				if (await evaluate(`Boolean(${expression})`)) return;
				assert.equal(child.exitCode, null);
				await delay(100);
			}
			fs.writeFileSync(
				path.join(area, `${label}-timeout.txt`),
				await evaluate("document.body.innerText"),
			);
			throw Error(`DOM condition not reached: ${expression}`);
		};
		await rpc("Runtime.enable");
		await until(
			"document.querySelector('.workspace-shell[data-ready=true]') || document.querySelector('.library-state') || document.querySelector('[role=alert]')",
		);
		assert.equal(
			desktopWindow(child.pid),
			"hidden background",
			"Tauri smoke window must stay hidden and unfocused",
		);
		return { evaluate, until, rpc, stop };
	} catch (error) {
		await stop();
		throw error;
	}
}

function fixtureProfile(name = "legacy", relativeFolder = []) {
	const profile = path.join(scratch, name);
	const books = path.join(profile, "books");
	const archiveFolder = path.join(books, ...relativeFolder);
	fs.mkdirSync(archiveFolder, { recursive: true });
	fs.writeFileSync(
		path.join(profile, "settings.json"),
		JSON.stringify({
			storePath: books,
			keepPath: books,
			favoriteArtistPath: books,
		}),
	);
	const db = new DatabaseSync(path.join(profile, "crawler.sqlite"));
	db.exec(
		"CREATE TABLE managed_library_files(path_key TEXT PRIMARY KEY,path TEXT,stamp TEXT,record_json TEXT,source_json TEXT,observed_at TEXT,moved_to TEXT,removed_at TEXT)",
	);
	const insert = db.prepare(
		"INSERT INTO managed_library_files VALUES(?,?,?,?,?,?,NULL,NULL)",
	);
	for (let n = 0; n < 65; n++) {
		const file = path.join(archiveFolder, `${n}.zip`);
		fs.writeFileSync(
			file,
			Buffer.from(
				"UEsDBBQAAAAAAAAAIQDuDp4lIwEAACMBAAALAAAAcGFnZTAwMS5wbmeJUE5HDQoaCgAAAA1JSERSAAAASAAAAGQIAgAAAKrh4V0AAADqSURBVHic7dwhDgJhDAXh2ckeiivgkYiVKAQHQaCQCCSH5ARIAv/sframyTNN03Ta7ReKJEqiJEqiJEqiJEqi5k+F5+PKCI7LZV2JSZRESZRESZRESZRESZRESZRESZRESZRESdS07e4HI1ESJVESJWvbBJ/OB0Zwv73WlZhESZRESZRESZRESZRESZRESZRESZRESZRESZRESZRESZRESZRESZRESZRESZRESZRESZRESZRESZRESZRESZRESZRETdsV92Akav7zXwOfXgmsNzGJkiiJkiiJmrbJYzASJVESJVES5a8b+JY3NJ8NT/LOx+sAAAAASUVORK5CYIJQSwECFAAUAAAAAAAAACEA7g6eJSMBAAAjAQAACwAAAAAAAAAAAAAAgAEAAAAAcGFnZTAwMS5wbmdQSwUGAAAAAAEAAQA5AAAATAEAAAAA",
				"base64",
			),
		);
		const s = fs.statSync(file, { bigint: true });
		insert.run(
			file.toLowerCase(),
			file,
			[s.dev, s.ino, s.size, s.mtimeNs, s.ctimeNs].join(":"),
			JSON.stringify({
				role: ["new", "store", "favorite", "favorite-artist"][n % 4],
				local: {
					title: `검증 도서 A${String(n).padStart(3, "0")}X`,
					artist: "테스트 작가",
				},
				sourceState: "unlinked",
				retained: n === 0,
			}),
			null,
			"2026",
		);
	}
	db.close();
	return profile;
}
const button = (label, selector = "button") =>
	`Array.from(document.querySelectorAll(${JSON.stringify(selector)})).find(b=>(b.innerText.trim()===${JSON.stringify(label)}||b.getAttribute('aria-label')===${JSON.stringify(label)})&&b.getClientRects().length)`;

export {
	area,
	binary,
	button,
	cli,
	cliStatus,
	delay,
	execute,
	fixtureProfile,
	hash,
	openDesktop,
	root,
	scratch,
};

export async function navigate(app, page, section) {
	if (
		await app.evaluate("Boolean(document.querySelector('.book-dialog[open]'))")
	)
		await app.evaluate(
			"Array.from(document.querySelectorAll('button')).find(b=>b.textContent==='상세 닫기').click()",
		);
	const mobile = await app.evaluate("innerWidth<768");
	if (mobile)
		await app.evaluate("document.querySelector('.menu-toggle').click()");
	const scope = mobile
		? "dialog[open] .workspace-nav"
		: ".workspace-sidebar .workspace-nav";
	const destination = button(page, `${scope} button`);
	await app.until(`Boolean(${destination})`);
	await app.evaluate(`${destination}.click()`);
	if (mobile)
		await app.until("!document.querySelector('dialog[open] .workspace-nav')");
	await app.until(
		`document.querySelector('.workspace-header h1')?.textContent===${JSON.stringify(page)}`,
	);
	if (section) {
		const tab = button(section, ".page-tabs [role=tab]");
		await app.until(`Boolean(${tab})`);
		await app.evaluate(`${tab}.click()`);
		await app.until(`${tab}?.getAttribute('aria-selected')==='true'`);
	}
	await app.until("!document.querySelector('.workspace-loading')");
}

export async function openRevisionReview(app) {
	await navigate(app, "작품 정리");
	const open = button("중복·개정판 검사");
	if (await app.evaluate(`Boolean(${open})`))
		await app.evaluate(`${open}.click()`);
	if (
		!(await app.evaluate("Boolean(document.querySelector('.revision-review'))"))
	) {
		const review = button("개정판 검토", "#curation-file-inspection button");
		await app.until(review);
		await app.evaluate(`${review}.click()`);
	}
	await app.until("document.querySelector('.revision-review')");
}

export async function openEarlierRetention(app) {
	await navigate(app, "신작 검토");
	const trigger = button("이전 보관 작업", ".review-screening footer button");
	await app.until(`Boolean(${trigger})`);
	await app.evaluate(`${trigger}.click()`);
	await app.until("document.querySelector('.review-retention-dialog[open]')");
}

export async function switchRandomWork(app) {
	const readyWork = `(() => {
		const work = document.querySelector('.random-book');
		return work?.querySelector('.random-cover img')?.naturalWidth > 0 &&
			work.querySelector('.random-scene img')?.naturalWidth > 0 &&
			work.querySelectorAll('.random-sample img').length === 3 &&
			work.querySelectorAll('.random-score-heading strong').length === 2 &&
			Array.from(work.querySelectorAll('.random-score-heading strong')).every(value => value.textContent.endsWith('점')) &&
			work.querySelectorAll('.library-work-actions button').length === 5;
	})()`;
	await app.until(readyWork);
	const previous = await app.evaluate(`(() => {
		const work = document.querySelector('.random-book');
		const previousMedia = work.querySelector('.random-media');
		const previousEvidence = work.querySelector('.random-evidence');
		const frame = () => {
			const selected = document.querySelector('.random-book');
			if (!selected || selected.dataset.fileId === file) return;
			const shape = {
				works: document.querySelectorAll('.random-book').length,
				media: selected.querySelectorAll('.random-media').length,
				evidence: selected.querySelectorAll('.random-evidence').length,
				actionGroups: selected.querySelectorAll('.library-work-actions').length,
			};
			if (JSON.stringify(shape) !== JSON.stringify(frames.at(-1))) frames.push(shape);
		};
		const file = work.dataset.fileId;
		const frames = [];
		const observer = new MutationObserver(frame);
		observer.observe(document.querySelector('.random-review'), { attributes: true, childList: true, characterData: true, subtree: true });
		window.reviewSwitchTrace = () => {
			observer.disconnect();
			delete window.reviewSwitchTrace;
			return {
				frames,
				leftover: [
					work.isConnected,
					previousMedia.isConnected,
					previousEvidence.isConnected,
				],
			};
		};
		return file;
	})()`);
	const next = button("다음 작품", ".random-toolbar button");
	await app.evaluate(`${next}.click()`);
	await app.until(
		`document.querySelector('.random-book') && document.querySelector('.random-book').dataset.fileId !== ${JSON.stringify(previous)}`,
	);
	const trace = await app.evaluate("window.reviewSwitchTrace()");
	assert.deepEqual(
		trace.frames,
		[{ works: 1, media: 1, evidence: 1, actionGroups: 1 }],
		"only one media, evidence and action group can belong to the new work",
	);
	assert.deepEqual(
		trace.leftover,
		[false, false, false],
		"the previous work and all its sections must detach",
	);
	await app.until(readyWork);
	assert(
		await app.evaluate("document.activeElement?.matches('.random-work-title')"),
		"focus must move to the new work",
	);
	return app.evaluate("document.querySelector('.random-book').dataset.fileId");
}

export async function closeRetentionDialog(app) {
	const close = button("보관 창 닫기", ".review-retention-dialog button");
	await app.until(`Boolean(${close})`);
	await app.evaluate(`${close}.click()`);
	await app.until("!document.querySelector('.review-retention-dialog[open]')");
}

export async function chooseOption(app, selector, label, suffix = false) {
	const trigger = `document.querySelector(${JSON.stringify(selector)})`;
	await app.until(
		`Boolean(${trigger}) && !${trigger}.matches(':disabled,[aria-disabled="true"]')`,
	);
	await app.evaluate(`${trigger}.focus()`);
	for (const type of ["keyDown", "keyUp"]) {
		await app.rpc("Input.dispatchKeyEvent", {
			type,
			key: "Enter",
			code: "Enter",
			windowsVirtualKeyCode: 13,
			text: type === "keyDown" ? "\r" : undefined,
		});
	}
	const match = suffix
		? `e.textContent.trim().endsWith(${JSON.stringify(label)})`
		: `e.textContent.trim()===${JSON.stringify(label)}`;
	const option = `Array.from(document.querySelectorAll('[role=option]')).find(e=>${match} && e.getBoundingClientRect().width>0)`;
	await app.until(`Boolean(${option})`);
	await app.evaluate(`${option}.click()`);
}

export async function fieldSelector(app, label) {
	const control = `Array.from(document.querySelectorAll('label')).find(node => node.textContent.trim() === ${JSON.stringify(label)})?.control`;
	await app.until(`${control}?.id`);
	const selector = await app.evaluate(`'#' + CSS.escape((${control}).id)`);
	assert(selector, `Missing field: ${label}`);
	return selector;
}
