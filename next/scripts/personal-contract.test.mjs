import assert from "node:assert/strict";
import test from "node:test";
import {
	decodeArtistShelves,
	decodePersonal,
	decodeRandom,
	decodeReviewSamples,
} from "../src/lib/personal.ts";

test("followed artist shelves validate the count and unique preview entries", () => {
	const view = {
		key: "작가",
		name: "작가",
		workCount: 1,
		previews: [{ fileId: "file", title: "작품", canPreview: true }],
	};
	assert.deepEqual(decodeArtistShelves([view]), [view]);
	assert.deepEqual(
		decodeArtistShelves([{ ...view, workCount: 0, previews: [] }])[0].previews,
		[],
	);
	assert.throws(() => decodeArtistShelves([{ ...view, workCount: 2 }]));
	assert.throws(() =>
		decodeArtistShelves([
			{ ...view, workCount: 2, previews: [...view.previews, ...view.previews] },
		]),
	);
	assert.throws(() => decodeArtistShelves([view, view]));
});

test("personal response validates explicit booleans and artist names", () => {
	assert.equal(
		decodePersonal({
			favorite: true,
			artists: [{ name: "작가", sourceName: "원래 작가", following: false }],
		}).favorite,
		true,
	);
	for (const x of [
		{ favorite: 1, artists: [] },
		{ favorite: false, artists: [{ name: "", following: true }] },
	])
		assert.throws(() => decodePersonal(x));
});
test("random response requires unreviewed stored files with recorded presentations", () => {
	const entry = {
		fileId: "f",
		title: "책",
		artists: [],
		collection: "store",
		format: "zip",
		fileState: "available",
		retained: false,
		reviewDecision: "unreviewed",
		reviewApplied: false,
		path: "C:/books/f.zip",
		rootPath: "C:/books",
		fileSize: 1,
		modifiedNs: "1",
		manualTitle: null,
		tags: [],
		sources: [],
	};
	const p = {
		item: { workId: "w", entry, presentations: 1 },
		total: 2,
		remaining: 1,
	};
	assert.equal(decodeRandom(p).item.entry.fileId, "f");
	for (const patch of [
		{ reviewDecision: "discard" },
		{ reviewDecision: "keep" },
		{ collection: "new" },
		{ fileState: "trashed" },
		{ fileState: "missing" },
	])
		assert.throws(() =>
			decodeRandom({
				...p,
				item: { ...p.item, entry: { ...entry, ...patch } },
			}),
		);
	assert.throws(() => decodeRandom({ ...p, remaining: 3 }));
	assert.throws(() => decodeRandom({ ...p, item: null }));
	assert.throws(() =>
		decodeRandom({ ...p, item: { ...p.item, presentations: 0 } }),
	);
	assert.equal(decodeRandom({ item: null, total: 2, remaining: 0 }).item, null);
});

test("review sample envelopes reject truncated and repeated pages", () => {
	const payload = new Uint8Array([
		2, 0, 0, 0, 8, 0, 0, 0, 0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a,
	]);
	assert.equal(decodeReviewSamples(payload.buffer)[0].page, 2);
	assert.throws(() => decodeReviewSamples(payload.buffer.slice(0, -1)));
	assert.throws(() =>
		decodeReviewSamples(new Uint8Array([...payload, ...payload]).buffer),
	);
});
