import assert from "node:assert/strict";
import test from "node:test";
import {
	decodeIntake,
	intakeProgressDelay,
	runIntakeCycle,
	runIntakeDispatch,
} from "../src/lib/intake.ts";

const base = {
	settings: {
		cursorUrl: "",
		downloadRoot: "",
		downloaderDir: "",
		preferred: [],
		excluded: [],
		autoStart: false,
	},
	configured: false,
	run: null,
	resumePhase: null,
	items: [],
	list: "recentDownloads",
	counts: {
		recentDownloads: 0,
		recentExcluded: 0,
		historyDownloads: 0,
		historyExcluded: 0,
	},
	total: 0,
	pending: 0,
	waiting: 0,
	activeDownloads: 0,
	awaitingReceipt: false,
	outputNeeded: 0,
	ready: 0,
	catalogRevision: 0,
	offset: 0,
};
test("intake rejects unknown states and ready items without a catalog file", () => {
	assert.deepEqual(decodeIntake(base), base);
	const item = {
		sourceKey: "e-hentai:101:aaaaaaaaaa",
		gid: "101",
		url: "https://e-hentai.org/g/101/aaaaaaaaaa/",
		title: "책",
		state: "ready",
		reason: null,
		priority: 0,
		fileId: null,
	};
	assert.throws(() =>
		decodeIntake({
			...base,
			counts: { ...base.counts, recentDownloads: 1 },
			total: 1,
			items: [item],
		}),
	);
	assert.throws(() =>
		decodeIntake({
			...base,
			counts: { ...base.counts, recentDownloads: 1 },
			total: 1,
			items: [{ ...item, state: "mystery" }],
		}),
	);
	assert.throws(() => decodeIntake({ ...base, pending: -1 }));
});

test("completed files with unresolved paths are checked even when downloads stop", () => {
	const waiting = decodeIntake({
		...base,
		counts: { ...base.counts, recentDownloads: 1 },
		total: 1,
		waiting: 1,
		outputNeeded: 1,
	});
	assert.equal(intakeProgressDelay(waiting), 10000);
	assert.equal(intakeProgressDelay(base), null);
});

test("monitoring follows the whole queue while reading an empty history tab", () => {
	const status = decodeIntake({
		...base,
		list: "historyExcluded",
		total: 1,
		counts: { ...base.counts, recentDownloads: 1 },
		waiting: 1,
		activeDownloads: 1,
	});
	assert.equal(intakeProgressDelay(status), 3000);
	assert.equal(
		intakeProgressDelay({ ...status, awaitingReceipt: true }),
		10000,
	);
});

test("download percentages preserve zero and unknown and reject values outside the range", () => {
	const row = {
		sourceKey: "e-hentai:101:aaaaaaaaaa",
		gid: "101",
		url: "https://e-hentai.org/g/101/aaaaaaaaaa/",
		title: "다운로드 진행률 검증",
		state: "downloading",
		reason: null,
		priority: 0,
		fileId: null,
	};
	const status = (downloadPercent) => ({
		...base,
		counts: { ...base.counts, recentDownloads: 1 },
		total: 1,
		waiting: 1,
		activeDownloads: 1,
		items: [{ ...row, downloadPercent }],
	});
	for (const value of [0, 61, 100, null]) {
		assert.equal(decodeIntake(status(value)).items[0].downloadPercent, value);
	}
	assert.throws(() => decodeIntake(status(101)));
});

test("stopping during crawl never dispatches and resumes through the same flow", async () => {
	let stopped = false;
	const calls = [];
	await runIntakeCycle(
		async (action) => {
			calls.push(action);
			if (action === "crawl") stopped = true;
			return { ...base, run: { state: "collecting" } };
		},
		() => stopped,
		() => {},
		async () => {},
	);
	assert.deepEqual(calls, ["prepare", "start", "crawl"]);
	const sequence = [];
	let pending = 0;
	await runIntakeCycle(
		async (action) => {
			sequence.push(action);
			if (action === "start") pending = 1;
			if (action === "dispatch") pending = 0;
			return {
				...base,
				run: { state: "complete" },
				pending,
				waiting: action === "dispatch" ? 1 : 0,
			};
		},
		() => false,
		() => {},
		async () => {},
	);
	assert.deepEqual(sequence, [
		"prepare",
		"start",
		"prepare",
		"dispatch",
		"sync",
	]);
});
test("resuming downloads after a stopped crawl skips the new collection", async () => {
	const calls = [];
	await runIntakeCycle(
		async (action) => {
			calls.push(action);
			return {
				...base,
				run: { state: "complete" },
				resumePhase: "downloads",
				pending: action === "prepare" ? 1 : 0,
				waiting: action === "dispatch" ? 1 : 0,
			};
		},
		() => false,
		() => {},
		async () => {},
	);
	assert.deepEqual(calls, ["prepare", "prepare", "dispatch", "sync"]);
});

test("no new work only checks downloader readiness before collection", async () => {
	const calls = [];
	await runIntakeCycle(
		async (action) => {
			calls.push(action);
			return { ...base, run: { state: "complete" } };
		},
		() => false,
		() => {},
		async () => {},
	);
	assert.deepEqual(calls, ["prepare", "start"]);
});

test("one batch continues through the remaining queue after a stop", async () => {
	let status = { ...base, total: 3, pending: 3 };
	let stopped = false;
	const calls = [];
	const step = async (action) => {
		calls.push(action);
		if (action === "dispatch") {
			status = { ...status, pending: status.pending - 1 };
			if (status.pending === 2) stopped = true;
		}
		return status;
	};
	await runIntakeDispatch(
		step,
		status,
		() => stopped,
		() => {},
	);
	assert.equal(status.pending, 2);
	stopped = false;
	await runIntakeDispatch(
		step,
		status,
		() => stopped,
		() => {},
	);
	assert.equal(status.pending, 0);
	await runIntakeDispatch(
		step,
		status,
		() => stopped,
		() => {},
	);
	assert.deepEqual(calls, [
		"prepare",
		"dispatch",
		"prepare",
		"dispatch",
		"dispatch",
	]);
});

test("a failed readiness check prevents the collection from starting", async () => {
	const calls = [];
	await assert.rejects(
		runIntakeCycle(
			async (action) => {
				calls.push(action);
				throw Error("다운로더 연결 실패");
			},
			() => false,
			() => {},
			async () => {},
		),
		/다운로더 연결 실패/,
	);
	assert.deepEqual(calls, ["prepare"]);
});

test("automatic file reconciliation stops when only held items remain", async () => {
	const calls = [];
	await runIntakeCycle(
		async (action) => {
			calls.push(action);
			return { ...base, run: { state: "complete" }, waiting: 1 };
		},
		() => false,
		() => {},
		async () => assert.fail("a held download must not keep the workflow busy"),
	);
	assert.deepEqual(calls, ["prepare", "start", "sync"]);
});

test("automatic reconciliation preserves the grace period for new receipts", async () => {
	const delays = [];
	let checks = 0;
	await runIntakeCycle(
		async (action) => {
			if (action === "sync") checks++;
			return {
				...base,
				run: { state: "complete" },
				waiting: 1,
				activeDownloads: checks < 2 ? 1 : 0,
			};
		},
		() => false,
		() => {},
		async (ms) => {
			delays.push(ms);
		},
	);
	assert.equal(checks, 2);
	assert.deepEqual(delays, [10000]);
});
