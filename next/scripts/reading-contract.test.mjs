import assert from "node:assert/strict";
import test from "node:test";
import { decodeReadingPage } from "../src/lib/reading.ts";
import {
	decodeReviewExecution,
	decodeReviewSession,
	loadScreening,
	saveScreeningPosition,
} from "../src/lib/review-session.ts";
import { ThumbnailQueue } from "../src/lib/thumbnail-queue.ts";

const entry = {
	fileId: "f",
	title: "책",
	artists: ["작가"],
	collection: "new",
	format: "zip",
	fileState: "available",
	retained: false,
	reviewDecision: "unreviewed",
	reviewApplied: false,
};
const value = {
	focused: null,
	items: [
		{
			entry,
			tags: ["theme:봄"],
			preferredArtists: [],
			score: 31,
			reasons: [{ kind: "saved_artist", value: "작가", works: 1, points: 31 }],
		},
	],
	total: 1,
	unavailable: 0,
	revision: 0,
	profile: {
		keptWorks: 1,
		explicitKeeps: 0,
		legacyKeptWorks: 1,
		preferredTags: 0,
	},
};
test("reading response keeps reasons accountable to profile and scores", () => {
	assert.equal(decodeReadingPage(value).items[0].reasons[0].works, 1);
	assert.deepEqual(decodeReadingPage(value).items[0].tags, ["theme:봄"]);
	for (const mutate of [
		(v) => (v.items[0].score = 100),
		(v) => (v.items[0].tags = [null]),
		(v) => (v.items[0].reasons[0].kind = "auto_keep"),
		(v) => (v.items[0].reasons[0].works = 2),
		(v) => (v.items[0].entry.reviewDecision = "keep"),
		(v) => (v.items[0].entry.fileState = "missing"),
		(v) => (v.profile.keptWorks = 2),
		(v) => (v.unavailable = 2),
	]) {
		const copy = structuredClone(value);
		mutate(copy);
		assert.throws(() => decodeReadingPage(copy));
	}
	const empty = {
		...value,
		items: [],
		total: 0,
		profile: {
			keptWorks: 0,
			explicitKeeps: 0,
			legacyKeptWorks: 0,
			preferredTags: 0,
		},
	};
	assert.equal(decodeReadingPage(empty).total, 0);
});

test("focused reading context is checked even outside the current result page", () => {
	const focused = structuredClone(value.items[0]);
	const p = { ...value, items: [], total: 0, focused };
	assert.equal(decodeReadingPage(p).focused.entry.fileId, "f");
	assert.throws(() =>
		decodeReadingPage({
			...p,
			focused: { ...focused, entry: { ...focused.entry, collection: "store" } },
		}),
	);
});

test("review rejects a partial list or duplicate ids", () => {
	assert.throws(() => decodeReadingPage({ ...value, total: 2 }));
	assert.throws(() =>
		decodeReadingPage({
			...value,
			total: 2,
			items: [...value.items, ...value.items],
		}),
	);
});

test("eager thumbnails stay bounded and skip queued work removed from the list", async () => {
	const queue = new ThumbnailQueue();
	const calls = [];
	const finish = [];
	const cancel = Array.from({ length: 6 }, (_, index) =>
		queue.schedule(() => {
			calls.push(index);
			return new Promise((resolve) => {
				finish[index] = resolve;
			});
		}),
	);
	assert.deepEqual(calls, [0, 1, 2, 3]);
	cancel[4]();
	finish[0]();
	await new Promise((resolve) => setImmediate(resolve));
	assert.deepEqual(calls, [0, 1, 2, 3, 5]);
	finish.forEach((resolve) => {
		resolve();
	});
});

test("staged review restores a completed receipt and rejects unknown phases and file actions", () => {
	const session = {
		id: "s",
		version: 4,
		phase: "summary",
		status: "complete",
		executionId: "p",
		index: 0,
		candidateId: null,
		pageIndex: 0,
		differencesOnly: false,
		scope: [],
		excludedFileIds: [],
		candidates: [],
	};
	assert.equal(decodeReviewSession(session).executionId, "p");
	assert.throws(() => decodeReviewSession({ ...session, phase: "applied" }));
	assert.throws(() => decodeReviewSession({ ...session, status: "completed" }));
	const row = {
		key: "1",
		candidateId: "case",
		kind: "trash",
		fileId: "loser",
		title: "이전 판본",
		sourcePath: "original.zip",
		targetPath: "trash.zip",
		detail: "개정판 교체",
		keeperId: "winner",
		seriesName: null,
		position: null,
		status: "completed",
		error: null,
	};
	const receipt = {
		id: "p",
		sessionId: "s",
		version: 4,
		state: "completed",
		items: [row],
	};
	assert.deepEqual(decodeReviewExecution(receipt).items, [
		{ ...row, replacedTitle: null },
	]);
	const replacement = {
		...row,
		kind: "series",
		seriesName: "푸른 분수",
		position: 3,
		replacedTitle: row.title,
	};
	assert.deepEqual(
		decodeReviewExecution({ ...receipt, items: [replacement] }).items,
		[replacement],
	);
	assert.throws(() =>
		decodeReviewExecution({ ...receipt, items: [{ ...row, kind: "unlink" }] }),
	);
	assert.throws(() =>
		decodeReviewExecution({
			...receipt,
			items: [{ ...row, status: "complete" }],
		}),
	);
});

test("screening position writes serialize and a remount reads the latest successful order", async (t) => {
	const original = globalThis.window;
	t.after(() => {
		if (original === undefined) delete globalThis.window;
		else globalThis.window = original;
	});
	let signal;
	let opened;
	const first = new Promise((resolve) => {
		opened = resolve;
	});
	const gate = new Promise((resolve) => {
		signal = resolve;
	});
	const events = [];
	let stored = { excludedFileIds: ["legacy"], page: 2 };
	globalThis.window = {
		__TAURI_INTERNALS__: {
			async invoke(command, payload) {
				if (command === "review_screening") {
					events.push("read");
					return stored;
				}
				assert.equal(command, "save_review_screening_position");
				events.push(payload.anchorFileId);
				if (payload.anchorFileId === "first") {
					opened();
					await gate;
					throw Error("write failed");
				}
				stored = { ...stored, ...payload, page: 0 };
			},
		},
	};
	assert.deepEqual(await loadScreening(), {
		...stored,
		doubleClickTimeMs: 500,
		artistFileIds: [],
		anchorFileId: null,
		anchorFocused: false,
		sortOrder: "personalized",
	});
	stored.doubleClickTimeMs = 700;
	const rejected = assert.rejects(
		saveScreeningPosition({
			anchorFileId: "first",
			anchorFocused: true,
			sortOrder: "registered",
		}),
		/write failed/,
	);
	await first;
	const next = saveScreeningPosition({
		anchorFileId: "last",
		anchorFocused: false,
		sortOrder: "title",
	});
	const reopen = loadScreening();
	assert.deepEqual(events, ["read", "first"]);
	signal();
	await Promise.all([rejected, next]);
	assert.deepEqual(await reopen, {
		doubleClickTimeMs: 700,
		artistFileIds: [],
		excludedFileIds: ["legacy"],
		page: 0,
		anchorFileId: "last",
		anchorFocused: false,
		sortOrder: "title",
	});
	assert.deepEqual(events, ["read", "first", "last", "read"]);
});
