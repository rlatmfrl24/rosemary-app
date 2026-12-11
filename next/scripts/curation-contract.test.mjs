import assert from "node:assert/strict";
import test from "node:test";
import {
	decodeOrganization,
	decodeRelation,
	decodeSeriesShelves,
} from "../src/lib/curation.ts";

test("series shelf previews keep the native positions and validate paging", () => {
	const series = {
		id: "series",
		name: "시리즈",
		workCount: 2,
		previews: [
			{ fileId: "one", title: "하늘", canPreview: true },
			{ fileId: "ten", title: "가나다", canPreview: false },
		],
	};
	const page = { total: 1, offset: 0, items: [series] };
	assert.deepEqual(decodeSeriesShelves(page), page);
	assert.throws(() => decodeSeriesShelves({ ...page, offset: 1 }));
	assert.throws(() => decodeSeriesShelves({ ...page, total: 2 }));
	assert.throws(() =>
		decodeSeriesShelves({ ...page, items: [{ ...series, workCount: 1 }] }),
	);
});

const book = {
	editionId: "a",
	workId: "a",
	title: "제목",
	artists: [],
	language: null,
	pages: 2,
	files: [],
	sources: [],
};
const relation = {
	id: "r",
	left: book,
	right: { ...book, editionId: "b" },
	suggestedKind: "revision",
	chosenKind: null,
	state: "pending",
	confidence: "source",
	reason: "원천",
	version: 1,
	stale: false,
	comparison: null,
};
test("curation rejects unknown judgments and broken page evidence", () => {
	assert.equal(decodeRelation(relation).suggestedKind, "revision");
	for (const change of [
		{ state: "auto_applied" },
		{ confidence: "certain" },
		{ version: -1 },
		{ suggestedKind: "merged" },
		{ comparison: { leftPages: 2 } },
	])
		assert.throws(() => decodeRelation({ ...relation, ...change }));
	assert.throws(() => decodeOrganization({}));
});

test("organization reads the shared artist candidate and validates its source", () => {
	const organization = {
		editionId: "a",
		artists: [],
		sourceArtists: [],
		artistOverride: false,
		editions: [],
		series: [],
		relations: [],
	};
	const artistCandidate = { names: ["Oreco"], source: "source_title" };
	assert.equal(decodeOrganization(organization).artistCandidate, null);
	assert.deepEqual(
		decodeOrganization({ ...organization, artistCandidate }).artistCandidate,
		artistCandidate,
	);
	assert.throws(() =>
		decodeOrganization({
			...organization,
			artistCandidate: { ...artistCandidate, source: "unverified" },
		}),
	);
});
