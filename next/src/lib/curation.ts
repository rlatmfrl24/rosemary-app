import { invoke } from "@tauri-apps/api/core";
import { array, bool, nullable, num, record, str } from "./library.ts";
import { decodeShelfWorks, SHELF_PAGE_SIZE, type ShelfWorks } from "./shelf.ts";
export const relationLabels = {
	duplicate: "중복",
	pages_added: "페이지 추가",
	revised: "페이지 수정",
	revision: "개정판",
	edition: "다른 판본",
	sequel: "후속편",
	related: "관련 작품",
};
export type RelationKind = keyof typeof relationLabels;
export interface EditionBrief {
	editionId: string;
	workId: string;
	title: string;
	artists: string[];
	language: string | null;
	pages: number | null;
	files: { fileId: string; state: string }[];
	sources: string[];
}
export interface Comparison {
	leftPages: number;
	rightPages: number;
	unchanged: number;
	added: number;
	removed: number;
	modified: number;
	orderChanged: boolean;
	sameContent: boolean;
}
export interface Relation {
	id: string;
	left: EditionBrief;
	right: EditionBrief;
	suggestedKind: RelationKind;
	chosenKind: RelationKind | null;
	state: string;
	confidence: string;
	reason: string;
	version: number;
	stale: boolean;
	comparison: Comparison | null;
}
export interface ShelfGroup {
	id: string;
	name: string;
	works: number;
	files: number;
}
export interface GroupPage {
	items: ShelfGroup[];
	total: number;
	offset: number;
}
export const seriesFilterLabels = {
	all: "전체",
	circle: "서클 명의",
	joint: "공동 명의",
	uncredited: "작가 미확인 포함",
} as const;
export type SeriesShelfFilter = keyof typeof seriesFilterLabels;
export interface SeriesShelf extends ShelfWorks {
	label?: string;
	id: string;
	name: string;
}
export interface SeriesShelfPage {
	items: SeriesShelf[];
	total: number;
	offset: number;
}
export const seriesCandidateIssues = {
	existing_series: "같은 이름 또는 이미 분류된 작품",
	mixed_notation: "권과 화 등 다른 종류의 번호",
	overlapping_works: "번호 또는 작품 중복",
	different_artists: "서로 다른 작가",
};
type SeriesCandidateIssue = keyof typeof seriesCandidateIssues;
export interface SeriesCandidate {
	id: string;
	name: string;
	issue: SeriesCandidateIssue | null;
	works: { fileId: string; title: string; position: number; marker: string }[];
}
export interface SeriesCandidates {
	examined: number;
	items: SeriesCandidate[];
}
export interface RelationPage {
	items: Relation[];
	total: number;
	offset: number;
}
export interface Organization {
	editionId: string;
	artists: string[];
	sourceArtists: string[];
	artistOverride: boolean;
	artistCandidate: {
		names: string[];
		source: "filename" | "source_title";
	} | null;
	editions: EditionBrief[];
	series: { id: string; name: string; position: number | null }[];
	relations: Relation[];
}
export interface Incoming {
	related: EditionBrief;
	kind: RelationKind;
	confidence: string;
	reason: string;
}
export interface GroupFilter {
	kind: "artist" | "series";
	id: string;
	name: string;
}
const choice = (x: unknown, values: readonly string[]) => {
	const s = str(x);
	if (!values.includes(s)) throw Error("관계 응답을 확인할 수 없습니다.");
	return s;
};
const kind = (x: unknown) =>
	choice(x, Object.keys(relationLabels)) as RelationKind;
const strings = (x: unknown) => array(x).map(str);
const confidence = (x: unknown) => choice(x, ["source", "content", "hint"]);
function brief(x: unknown): EditionBrief {
	const v = record(x);
	return {
		editionId: str(v.editionId),
		workId: str(v.workId),
		title: str(v.title),
		artists: strings(v.artists),
		language: nullable(v.language),
		pages: v.pages === null ? null : num(v.pages),
		files: array(v.files).map((x) => {
			const r = record(x);
			return { fileId: str(r.fileId), state: str(r.state) };
		}),
		sources: strings(v.sources),
	};
}
export function decodeRelation(x: unknown): Relation {
	const r = record(x);
	let comparison: Comparison | null = null;
	if (r.comparison !== null) {
		const c = record(r.comparison);
		comparison = {
			leftPages: num(c.leftPages),
			rightPages: num(c.rightPages),
			unchanged: num(c.unchanged),
			added: num(c.added),
			removed: num(c.removed),
			modified: num(c.modified),
			orderChanged: bool(c.orderChanged),
			sameContent: bool(c.sameContent),
		};
	}
	return {
		id: str(r.id),
		left: brief(r.left),
		right: brief(r.right),
		suggestedKind: kind(r.suggestedKind),
		chosenKind: r.chosenKind === null ? null : kind(r.chosenKind),
		state: choice(r.state, ["pending", "accepted", "rejected"]),
		confidence: confidence(r.confidence),
		reason: str(r.reason),
		version: num(r.version),
		stale: bool(r.stale),
		comparison,
	};
}
function group(x: unknown): ShelfGroup {
	const r = record(x);
	return {
		id: str(r.id),
		name: str(r.name),
		works: num(r.works),
		files: num(r.files),
	};
}
export function decodeOrganization(x: unknown): Organization {
	const r = record(x);
	return {
		editionId: str(r.editionId),
		artists: strings(r.artists),
		sourceArtists: strings(r.sourceArtists),
		artistOverride: bool(r.artistOverride),
		artistCandidate: decodeArtistCandidate(r.artistCandidate),
		editions: array(r.editions).map(brief),
		series: array(r.series).map((x) => {
			const v = record(x);
			return {
				id: str(v.id),
				name: str(v.name),
				position: v.position === null ? null : num(v.position),
			};
		}),
		relations: array(r.relations).map(decodeRelation),
	};
}

function decodeArtistCandidate(
	value: unknown,
): Organization["artistCandidate"] {
	if (value === undefined || value === null) return null;
	const candidate = record(value);
	const names = strings(candidate.names);
	const source = str(candidate.source);
	if (!names.length || (source !== "filename" && source !== "source_title"))
		throw Error("작가 후보 응답을 확인할 수 없습니다.");
	return { names, source };
}
// Coalesce initial indexing when multiple panels request it at once.
let refreshing: Promise<void> | undefined;
export function refreshCuration() {
	if (!refreshing)
		refreshing = invoke("curation_refresh")
			.then(() => {})
			.finally(() => {
				refreshing = undefined;
			});
	return refreshing;
}
export async function relations(
	filter: string,
	offset = 0,
	kind: RelationKind | null = null,
): Promise<RelationPage> {
	await refreshCuration();
	const r = record(
		await invoke("curation_relations", { filter, kind, offset }),
	);
	return {
		items: array(r.items).map(decodeRelation),
		total: num(r.total),
		offset: num(r.offset),
	};
}
export async function groups(
	kind: string,
	query = "",
	offset = 0,
): Promise<GroupPage> {
	await refreshCuration();
	const r = record(await invoke("curation_groups", { kind, query, offset }));
	return {
		items: array(r.items).map(group),
		total: num(r.total),
		offset: num(r.offset),
	};
}
export function decodeSeriesShelves(value: unknown): SeriesShelfPage {
	const page = record(value);
	const total = num(page.total);
	const offset = num(page.offset);
	const items = array(page.items).map((value) => {
		const shelf = record(value);
		const id = str(shelf.id);
		const name = str(shelf.name);
		if (!id || id.length > 128 || !name.trim())
			throw new Error("시리즈 정보를 확인해주세요.");
		const label = shelf.label === undefined ? undefined : str(shelf.label);
		if (label !== undefined && !label.trim())
			throw new Error("시리즈 표시명을 확인해주세요.");
		return {
			id,
			name,
			...(label === undefined ? {} : { label }),
			...decodeShelfWorks(shelf),
		};
	});
	if (
		offset % SHELF_PAGE_SIZE ||
		offset > total ||
		items.length !== Math.min(SHELF_PAGE_SIZE, total - offset) ||
		new Set(items.map(({ id }) => id)).size !== items.length
	)
		throw new Error("시리즈 목록의 조회 범위를 확인해주세요.");
	return { items, total, offset };
}
export async function seriesShelves(
	query: string,
	offset: number,
	filter: SeriesShelfFilter = "all",
) {
	return decodeSeriesShelves(
		await invoke("curation_series_shelves", { query, offset, filter }),
	);
}
export function decodeSeriesCandidates(value: unknown): SeriesCandidates {
	const result = record(value);
	const items = array(result.items).map((value) => {
		const candidate = record(value);
		const id = str(candidate.id);
		const name = str(candidate.name);
		const issue =
			candidate.issue === null
				? null
				: (choice(
						candidate.issue,
						Object.keys(seriesCandidateIssues),
					) as SeriesCandidateIssue);
		const works = array(candidate.works).map((value) => {
			const work = record(value);
			return {
				fileId: str(work.fileId),
				title: str(work.title),
				position: num(work.position),
				marker: str(work.marker),
			};
		});
		if (
			!/^[0-9a-f]{64}$/.test(id) ||
			!name.trim() ||
			works.length < 2 ||
			works.some(
				(work, index) =>
					!work.fileId ||
					!work.title ||
					!work.marker ||
					!Number.isInteger(work.position) ||
					work.position < 0 ||
					work.position > 99999 ||
					(index > 0 &&
						(issue
							? work.position < works[index - 1].position
							: work.position <= works[index - 1].position)),
			) ||
			new Set(works.map(({ fileId }) => fileId)).size !== works.length
		)
			throw new Error("시리즈 후보 응답을 확인해주세요.");
		return { id, name, issue, works };
	});
	const examined = num(result.examined);
	if (
		examined < items.reduce((total, item) => total + item.works.length, 0) ||
		new Set(items.map(({ id }) => id)).size !== items.length
	)
		throw new Error("시리즈 후보 수를 확인해주세요.");
	return { examined, items };
}
export async function seriesCandidates() {
	return decodeSeriesCandidates(await invoke("curation_series_candidates"));
}
export async function approveSeriesCandidate(candidateId: string) {
	return group(
		await invoke("curation_approve_series_candidate", { candidateId }),
	);
}
export async function organization(fileId: string) {
	await refreshCuration();
	return decodeOrganization(await invoke("curation_organization", { fileId }));
}
export async function incoming(sourceKey: string): Promise<Incoming[]> {
	await refreshCuration();
	return array(await invoke("curation_incoming", { sourceKey })).map((x) => {
		const r = record(x);
		return {
			related: brief(r.related),
			kind: kind(r.kind),
			confidence: confidence(r.confidence),
			reason: str(r.reason),
		};
	});
}
export type Decision =
	| { action: "reject" | "reset" }
	| {
			action: "approve";
			kind: RelationKind;
			seriesId: string | null;
			reverse: boolean;
	  };
export async function decide(r: Relation, decision: Decision) {
	return decodeRelation(
		await invoke("curation_decide", { id: r.id, version: r.version, decision }),
	);
}
export async function accept(items: Relation[]) {
	return array(
		await invoke("curation_accept", {
			items: items.map((r) => [r.id, r.version]),
		}),
	).map(decodeRelation);
}
export async function compare(left: string, right: string) {
	return decodeRelation(await invoke("curation_compare", { left, right }));
}
export async function setAlias(from: string, to: string | null) {
	await invoke("curation_alias", { from, to });
}
export async function setArtists(fileId: string, names: string[] | null) {
	await invoke("curation_artists", { fileId, names });
}
export async function saveSeries(id: string | null, name: string) {
	return group(await invoke("curation_series", { id, name }));
}
export async function createSeriesForBook(
	name: string,
	fileId: string,
	position: number | null,
) {
	return group(await invoke("curation_series", { name, fileId, position }));
}
export async function assignSeries(
	fileId: string,
	seriesId: string,
	position: number | null,
	remove = false,
) {
	await invoke("curation_membership", { fileId, seriesId, position, remove });
}

export async function propose(left: string, right: string) {
	return decodeRelation(await invoke("curation_propose", { left, right }));
}
