import assert from "node:assert/strict";
import test from "node:test";
import { LatestRequest } from "../src/lib/latest-request.ts";

test("new input discards older success and older error", async () => {
	const gate = new LatestRequest();
	const seen = [];
	let oldResolve;
	let oldReject;
	const first = gate.run(
		() => new Promise((resolve) => (oldResolve = resolve)),
		(v) => seen.push(v),
		(e) => seen.push(e),
	);
	gate.invalidate();
	await gate.run(
		() => Promise.resolve("new"),
		(v) => seen.push(v),
		(e) => seen.push(e),
	);
	oldResolve("old");
	await first;
	assert.deepEqual(seen, ["new"]);
	const failing = gate.run(
		() => new Promise((_, reject) => (oldReject = reject)),
		(v) => seen.push(v),
		(e) => seen.push(e),
	);
	gate.invalidate();
	oldReject("old error");
	await failing;
	assert.deepEqual(seen, ["new"]);
});

test("progress is accepted only during the latest active request", async () => {
	const gate = new LatestRequest();
	let reportFirst;
	let completeFirst;
	const first = gate.run(
		(isCurrent) =>
			new Promise((resolve) => {
				reportFirst = isCurrent;
				completeFirst = resolve;
			}),
		() => {},
		() => {},
	);
	assert.equal(typeof reportFirst, "function");
	assert.equal(reportFirst(), true);
	let reportSecond;
	await gate.run(
		async (isCurrent) => {
			reportSecond = isCurrent;
			assert.equal(reportFirst(), false);
			assert.equal(reportSecond(), true);
		},
		() => {},
		(error) => {
			throw error;
		},
	);
	assert.equal(reportSecond(), false);
	completeFirst();
	await first;
});
