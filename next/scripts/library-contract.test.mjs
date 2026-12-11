import assert from "node:assert/strict";
import test from "node:test";
import { decodeCatalogPage, displayPath } from "../src/lib/library.ts";
import { decodeRecoveryPage } from "../src/lib/recovery.ts";
import { decodeRetention } from "../src/lib/review.ts";

test("recovery rejects a selected file outside the proposed candidates", () => {
	const summary = {
		id: "r",
		state: "prepared",
		backupPath: "backup",
		catalogId: "catalog",
		total: 1,
		unchanged: 0,
		verified: 0,
		needsConfirmation: 1,
		missing: 0,
		selected: 0,
		currentReviews: 0,
		backupReviews: 0,
		scanIssues: [],
	};
	const value = {
		summary,
		total: 1,
		offset: 0,
		items: [
			{
				fileId: "f",
				title: "책",
				oldPath: "old",
				status: "needs_confirmation",
				candidates: [],
				selected: null,
			},
		],
	};
	assert.equal(decodeRecoveryPage(value).items[0].selected, null);
	assert.throws(() =>
		decodeRecoveryPage({
			...value,
			items: [{ ...value.items[0], selected: "not-proposed" }],
		}),
	);
	assert.throws(() =>
		decodeRecoveryPage({ ...value, summary: { ...summary, selected: 2 } }),
	);
});

test("catalog page rejects invalid native responses", () => {
	assert.throws(() => decodeCatalogPage({ items: [], total: -1, revision: 0 }));
	assert.throws(() =>
		decodeCatalogPage({ items: [{ fileId: "f" }], total: 1, revision: 0 }),
	);
	assert.throws(() =>
		decodeCatalogPage({ items: [], total: 2 ** 54, revision: 0 }),
	);
	assert.deepEqual(decodeCatalogPage({ items: [], total: 0, revision: 2 }), {
		items: [],
		total: 0,
		revision: 2,
	});
});

test("retention previews retain per-book issues and validate their messages", () => {
	const value = {
		id: "b",
		state: "prepared",
		artistRetention: false,
		rootPath: "C:\\Store",
		items: [],
		completed: 0,
		relinked: 0,
		pending: 0,
		issues: [
			{
				fileId: "missing",
				title: "누락 책",
				path: "C:\\Books\\missing.zip",
				message: "파일 없음",
			},
		],
	};
	assert.deepEqual(decodeRetention(value).issues, value.issues);
	assert.throws(() =>
		decodeRetention({
			...value,
			issues: [{ ...value.issues[0], message: 42 }],
		}),
	);
});

test("relinked files never count as completed source removal", () => {
	const v = {
		id: "b",
		state: "reconciled",
		artistRetention: false,
		rootPath: "C:\\Store",
		items: [
			{
				id: "i",
				fileId: "f",
				title: "책",
				sourcePath: "old",
				targetPath: "new",
				phase: "relinked",
				error: null,
				resolution: "이전 원본 정리 미확정",
			},
		],
		issues: [],
		completed: 0,
		relinked: 1,
		pending: 0,
	};
	assert.equal(decodeRetention(v).relinked, 1);
	assert.throws(() => decodeRetention({ ...v, completed: 1, relinked: 0 }));
});

test("native paths remain readable as ordinary drive and network paths", () => {
	assert.equal(displayPath("\\\\?\\C:\\Books\\책.zip"), "C:\\Books\\책.zip");
	assert.equal(
		displayPath("\\\\?\\UNC\\server\\Books\\책.zip"),
		"\\\\server\\Books\\책.zip",
	);
	assert.equal(displayPath("C:\\Books\\책.zip"), "C:\\Books\\책.zip");
});
