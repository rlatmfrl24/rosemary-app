import { Channel, invoke } from "@tauri-apps/api/core";
import { array, bool, nullable, num, record, str } from "./library.ts";

export const quickLabels = {
	revision: "개정판",
	series: "시리즈",
	duplicate: "중복",
	metadata: "정보 보완",
} as const;
export type QuickKind = keyof typeof quickLabels;
export const quickButtonLabels: Record<QuickKind, string> = {
	revision: "개정판 비교",
	series: "시리즈 편입",
	duplicate: "중복 정리",
	metadata: "정보 보완",
};

function oneOf<T extends string>(x: unknown, choices: readonly T[]): T {
	const value = choices.find((choice) => choice === x);
	if (!value) throw new Error("작품 정리 응답을 확인할 수 없습니다.");
	return value;
}
const kinds = ["revision", "series", "duplicate", "metadata"] as const;
const states = ["pending", "held", "running", "done"] as const;
export type QuickState = (typeof states)[number];

export function decodeQuickBook(value: unknown) {
	const r = record(value);
	return {
		fileId: str(r.fileId),
		title: str(r.title),
		collection: str(r.collection),
	};
}
export type QuickBook = ReturnType<typeof decodeQuickBook>;

export function decodeQuickCandidate(value: unknown) {
	const r = record(value);
	const books = array(r.books).map(decodeQuickBook);
	if (!books.length) throw new Error("비교할 작품 정보가 없습니다.");
	return {
		id: str(r.id),
		kind: oneOf(r.kind, kinds),
		state: oneOf(r.state, states),
		books,
		reason: str(r.reason),
	};
}
export type QuickCandidate = ReturnType<typeof decodeQuickCandidate>;
export function candidateTitle(candidate: QuickCandidate, anchor?: string) {
	const related = candidate.books.filter((item) => item.fileId !== anchor);
	if (related.length === 0) return candidate.books[0].title;
	return related.length > 2
		? `${related[0].title} 외 ${related.length - 1}편`
		: related.map((item) => item.title).join(" · ");
}

const strings = (value: unknown) => array(value).map(str);
const optionalNumber = (value: unknown) => (value === null ? null : num(value));
function edition(value: unknown) {
	const r = record(value);
	return {
		book: decodeQuickBook(r.book),
		path: str(r.path),
		size: optionalNumber(r.size),
		finalPath: nullable(r.finalPath),
		storageProblem: nullable(r.storageProblem),
	};
}
export type QuickEdition = ReturnType<typeof edition>;

function page(value: unknown) {
	if (value === null) return null;
	const r = record(value);
	return {
		number: num(r.number),
		width: optionalNumber(r.width),
		height: optionalNumber(r.height),
	};
}
export type ComparedPage = NonNullable<ReturnType<typeof page>>;
const changes = [
	"unchanged",
	"resolution",
	"reencoded",
	"changed",
	"leftOnly",
	"rightOnly",
] as const;
function diff(value: unknown) {
	if (value === null) return null;
	const r = record(value);
	return {
		rows: array(r.rows).map((value) => {
			const row = record(value);
			return {
				left: page(row.left),
				right: page(row.right),
				change: oneOf(row.change, changes),
			};
		}),
		leftOnly: num(r.leftOnly),
		rightOnly: num(r.rightOnly),
		changed: num(r.changed),
		reordered: bool(r.reordered),
		complete: bool(r.complete),
		exact: bool(r.exact),
	};
}

function seriesSlot(value: unknown) {
	const r = record(value);
	return {
		book: decodeQuickBook(r.book),
		position: optionalNumber(r.position),
		available: bool(r.available),
	};
}
function series(value: unknown) {
	const r = record(value);
	return {
		name: str(r.name),
		seriesId: nullable(r.seriesId),
		before: array(r.before).map(seriesSlot),
		after: array(r.after).map(seriesSlot),
		gaps: array(r.gaps).map((value) => {
			const [first, last] = array(value).map(num);
			return first === last ? String(first) : `${first}–${last}`;
		}),
		issue: nullable(r.issue),
		groupIssue: nullable(r.groupIssue ?? null),
		unordered: bool(r.unordered ?? false),
		eligibleFileIds:
			r.eligibleFileIds == null ? null : strings(r.eligibleFileIds),
		deferred: array(r.deferred ?? []).map(seriesSlot),
		replaces: r.replaces == null ? null : seriesSlot(r.replaces),
		conflicts: array(r.conflicts).map(decodeQuickCandidate),
	};
}
export type QuickSeries = ReturnType<typeof series>;

function metadata(value: unknown) {
	const r = record(value);
	return {
		title: str(r.title),
		artists: strings(r.artists),
		tags: strings(r.tags),
		suggestedArtists: strings(r.suggestedArtists),
		filename: str(r.filename),
		manualTitle: bool(r.manualTitle),
		manualArtists: bool(r.manualArtists),
		manualTags: bool(r.manualTags),
		sources: array(r.sources).map((value) => {
			const s = record(value);
			return {
				provider: str(s.provider),
				nativeId: str(s.nativeId),
				originalTitle: nullable(s.originalTitle),
				japaneseTitle: nullable(s.japaneseTitle),
			};
		}),
	};
}
export type QuickMetadata = ReturnType<typeof metadata>;

export function decodeQuickDetails(value: unknown) {
	const r = record(value);
	const type = oneOf(r.type, ["files", "series", "metadata"] as const);
	if (type === "metadata") return { type, current: metadata(r.current) };
	if (type === "series") return { type, plan: series(r.plan) };
	const [left, right, ...rest] = array(r.editions).map(edition);
	if (!left || !right || rest.length)
		throw new Error("비교할 두 파일을 확인할 수 없습니다.");
	return {
		type,
		editions: [left, right] as const,
		diff: diff(r.diff),
		comparisonIssue: nullable(r.comparisonIssue ?? null),
		identicalArchive: bool(r.identicalArchive),
		suggestedKeeper: nullable(r.suggestedKeeper),
		alternative:
			r.alternative === null ? null : decodeQuickCandidate(r.alternative),
	};
}
export type QuickFileDetails = Extract<
	ReturnType<typeof decodeQuickDetails>,
	{ type: "files" }
>;
export type QuickAction =
	| {
			type:
				| "hold"
				| "enroll"
				| "dismissSeries"
				| "keepSeparate"
				| "confirmMissingMetadata";
	  }
	| { type: "keep"; fileId: string }
	| { type: "enrollNew"; fileIds: string[] }
	| {
			type: "saveMetadata";
			title: string | null;
			artists: string[] | null;
			tags: string[] | null;
	  };
function action(value: unknown): QuickAction {
	const r = record(value);
	const type = oneOf(r.type, [
		"hold",
		"keepSeparate",
		"confirmMissingMetadata",
		"enroll",
		"dismissSeries",
		"enrollNew",
		"keep",
		"saveMetadata",
	] as const);
	if (type === "keep") return { type, fileId: str(r.fileId) };
	if (type === "enrollNew") return { type, fileIds: strings(r.fileIds) };
	if (type === "saveMetadata")
		return {
			type,
			title: nullable(r.title),
			artists: r.artists === null ? null : strings(r.artists),
			tags: r.tags === null ? null : strings(r.tags),
		};
	return { type };
}
export function decodeQuickResult(value: unknown) {
	const r = record(value);
	return {
		state: oneOf(r.state, states),
		message: nullable(r.message),
		action: action(r.action),
		previousRevision: num(r.previousRevision),
		revision: num(r.revision),
		removedFromReview: strings(r.removedFromReview),
		keeperId: nullable(r.keeperId),
		keeperPath: nullable(r.keeperPath),
	};
}
export type QuickResult = ReturnType<typeof decodeQuickResult>;
export function decodeQuickPreview(value: unknown) {
	const r = record(value);
	return {
		candidate: decodeQuickCandidate(r.candidate),
		token: str(r.token),
		details: decodeQuickDetails(r.details),
		result: r.result === null ? null : decodeQuickResult(r.result),
	};
}
export type QuickPreview = ReturnType<typeof decodeQuickPreview>;

export async function quickFiles(files: string[]) {
	return array(await invoke("curation_quick_files", { files })).map(
		decodeQuickCandidate,
	);
}
export async function quickQueue(
	kind: QuickKind,
	filter: QuickState,
	offset: number,
) {
	const r = record(
		await invoke("curation_quick_queue", { kind, filter, offset }),
	);
	return {
		items: array(r.items).map(decodeQuickCandidate),
		total: num(r.total),
	};
}
export type DuplicateScanProgress = { completed: number; total: number };

export async function scanDuplicateHashes(
	onProgress: (progress: DuplicateScanProgress) => void,
) {
	const progress = new Channel<DuplicateScanProgress>((step) => {
		if (
			Number.isSafeInteger(step?.completed) &&
			Number.isSafeInteger(step.total) &&
			step.completed >= 0 &&
			step.completed <= step.total
		)
			onProgress(step);
	});
	const r = record(await invoke("curation_duplicate_scan", { progress }));
	const report = {
		total: num(r.total),
		hashed: num(r.hashed),
		reused: num(r.reused),
		skipped: num(r.skipped),
		groups: num(r.groups),
		copies: num(r.copies),
	};
	if (
		report.hashed + report.reused + report.skipped !== report.total ||
		report.groups > report.copies ||
		report.groups + report.copies > report.hashed + report.reused
	)
		throw new Error("파일 해시 검사 결과를 확인할 수 없습니다.");
	return report;
}

export interface HeldRevisionSource {
	run: string;
	index: number;
}

export async function heldRevisions() {
	const value: unknown = await invoke("curation_held_revisions");
	if (value === null) return null;
	const report = record(value);
	return {
		run: str(report.run),
		rows: array(report.rows).map((value) => {
			const r = record(value);
			const titles = array(r.titles).map(str);
			const pages = array(r.pages).map((p) => (p === null ? null : num(p)));
			if (titles.length !== 2 || pages.length !== 2)
				throw new Error("보류 작품 쌍을 확인해주세요.");
			return {
				index: num(r.index),
				titles,
				group: str(r.group),
				reason: str(r.reason),
				available: num(r.available),
				priority: str(r.priority),
				pages,
				orderedMatches: num(r.orderedMatches),
				coverage: num(r.coverage),
				status: str(r.status),
				candidate:
					r.candidate === null ? null : decodeQuickCandidate(r.candidate),
			};
		}),
	};
}
export type HeldRevisionReport = NonNullable<
	Awaited<ReturnType<typeof heldRevisions>>
>;

export async function quickPreview(
	candidate: QuickCandidate,
	anchor?: string,
	held?: HeldRevisionSource,
	eligibleFileIds?: string[],
) {
	return decodeQuickPreview(
		await invoke("curation_quick_preview", {
			id: candidate.id,
			kind: candidate.kind,
			anchor: anchor ?? candidate.books[0].fileId,
			held,
			eligibleFileIds,
			seriesMembers:
				eligibleFileIds && candidate.kind === "series"
					? candidate.books
							.filter((book) => book.collection === "new")
							.map((book) => book.fileId)
					: undefined,
		}),
	);
}
export async function quickApprove(
	id: string,
	token: string,
	action: QuickAction,
) {
	return decodeQuickResult(
		await invoke("curation_quick_approve", { id, token, action }),
	);
}
export async function quickResume(id: string) {
	return decodeQuickResult(await invoke("curation_quick_resume", { id }));
}
export async function quickStop(id: string) {
	return decodeQuickResult(await invoke("curation_quick_stop", { id }));
}
export async function quickPage(fileId: string, number: number) {
	const bytes = await invoke<ArrayBuffer>("curation_quick_page_preview", {
		fileId,
		number,
	});
	return bytes instanceof ArrayBuffer && bytes.byteLength
		? URL.createObjectURL(new Blob([bytes], { type: "image/png" }))
		: null;
}
