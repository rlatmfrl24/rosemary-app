import { Channel, invoke } from "@tauri-apps/api/core";
import {
	array,
	type CatalogItem,
	decodeCatalogItem,
	num,
	record,
	str,
} from "./library.ts";
import { decodeQuickCandidate, type QuickCandidate } from "./quick-curation.ts";
export interface ReadingReason {
	kind: "preferred_tag" | "followed_artist" | "saved_artist" | "saved_tag";
	value: string;
	works: number;
	points: number;
}
export interface ReadingRecommendation {
	score: number;
	reasons: ReadingReason[];
}
export interface ReadingItem extends ReadingRecommendation {
	tags: string[];
	preferredArtists: string[];
	entry: CatalogItem;
}
export interface ReadingProfile {
	keptWorks: number;
	explicitKeeps: number;
	legacyKeptWorks: number;
	preferredTags: number;
}
export interface ReadingPage {
	reviewCases: ReviewCase[];
	quickOptions: QuickCandidate[];
	items: ReadingItem[];
	focused: ReadingItem | null;
	total: number;
	unavailable: number;
	folderWarning?: string;
	revision: number;
	profile: ReadingProfile;
}
export interface ReviewCase {
	newSeries: boolean;
	pendingNewSeries: string[];
	candidate: QuickCandidate;
	fileIds: string[];
	name: string;
	credits: string[];
	eligibleFileIds: string[];
	blockedCount: number;
}
function decodeReviewCase(value: unknown): ReviewCase {
	const r = record(value);
	const candidate = decodeQuickCandidate(r.candidate);
	const fileIds = array(r.fileIds).map(str);
	const eligibleFileIds = array(r.eligibleFileIds).map(str);
	if (
		candidate.kind === "metadata" ||
		candidate.state === "done" ||
		!fileIds.length ||
		new Set(fileIds).size !== fileIds.length ||
		fileIds.some((id) => !candidate.books.some((b) => b.fileId === id)) ||
		eligibleFileIds.some((id) => !fileIds.includes(id))
	)
		throw Error("신작 검토 후보의 분류를 확인해주세요.");
	return {
		newSeries: r.newSeries === true,
		pendingNewSeries: array(r.pendingNewSeries ?? []).map(str),
		candidate,
		fileIds,
		eligibleFileIds,
		name: str(r.name),
		credits: array(r.credits).map(str),
		blockedCount: num(r.blockedCount),
	};
}
export interface ReviewWorkProgress {
	completed: number;
	total: number;
}
export function decodeRecommendation(
	x: unknown,
	historyTotal = Number.POSITIVE_INFINITY,
	allowFollow = false,
): ReadingRecommendation {
	const v = record(x);
	const bad = () => {
		throw Error("추천 응답의 근거를 확인할 수 없습니다.");
	};
	const reasons = array(v.reasons).map((x): ReadingReason => {
		const e = record(x);
		const kind = str(e.kind);
		if (
			!["preferred_tag", "saved_artist", "saved_tag"].includes(kind) &&
			!(allowFollow && kind === "followed_artist")
		)
			return bad();
		const value = str(e.value);
		const works = num(e.works);
		const points = num(e.points);
		if (!value.trim() || works > historyTotal) bad();
		if (
			kind === "preferred_tag" || kind === "followed_artist"
				? works !== 0 || points !== 40
				: works === 0 ||
					points !== (kind === "saved_artist" ? 30 : 10) + Math.min(works, 10)
		)
			bad();
		return { kind: kind as ReadingReason["kind"], value, works, points };
	});
	const score = num(v.score);
	if (
		score !== reasons.reduce((n, r) => n + r.points, 0) ||
		reasons.length > (allowFollow ? 8 : 7) ||
		reasons.filter((r) => r.kind === "saved_artist").length > 1 ||
		reasons.filter((r) => r.kind === "followed_artist").length > 1 ||
		reasons.filter((r) => r.kind === "preferred_tag").length > 3 ||
		reasons.filter((r) => r.kind === "saved_tag").length > 3 ||
		new Set(reasons.map((r) => `${r.kind}:${r.value}`)).size !== reasons.length
	)
		bad();
	return { score, reasons };
}

export function decodeReadingPage(x: unknown): ReadingPage {
	const r = record(x);
	const p = record(r.profile);
	const profile: ReadingProfile = {
		keptWorks: num(p.keptWorks),
		explicitKeeps: num(p.explicitKeeps),
		legacyKeptWorks: num(p.legacyKeptWorks),
		preferredTags: num(p.preferredTags),
	};
	const bad = () => {
		throw Error("읽기 대기열 응답의 근거를 확인할 수 없습니다.");
	};
	if (profile.keptWorks !== profile.explicitKeeps + profile.legacyKeptWorks)
		bad();
	const item = (x: unknown): ReadingItem => {
		const v = record(x);
		const entry = decodeCatalogItem(v.entry);
		if (
			entry.collection !== "new" ||
			entry.reviewDecision !== "unreviewed" ||
			entry.reviewApplied ||
			entry.fileState !== "available"
		)
			bad();
		const preferredArtists = array(v.preferredArtists).map(str);
		if (preferredArtists.some((name) => !entry.artists.includes(name))) bad();
		return {
			entry,
			tags: array(v.tags).map(str),
			preferredArtists,
			...decodeRecommendation(v, profile.keptWorks),
		};
	};
	const items = array(r.items).map(item);
	const focused = r.focused === null ? null : item(r.focused);
	const total = num(r.total);
	const unavailable = num(r.unavailable);
	if (
		total !== items.length ||
		unavailable > total ||
		new Set(items.map((i) => i.entry.fileId)).size !== items.length
	)
		bad();
	return {
		items,
		reviewCases: array(r.reviewCases ?? []).map(decodeReviewCase),
		quickOptions: array(r.quickOptions ?? []).map(decodeQuickCandidate),
		focused,
		total,
		unavailable,
		folderWarning:
			r.folderWarning === undefined ? undefined : str(r.folderWarning),
		revision: num(r.revision),
		profile,
	};
}
export async function readingQueue(
	order: string,
	focusFileId: string | null,
	hiddenFileIds: readonly string[],
	onFolderProgress: (progress: ReviewWorkProgress) => void,
	seriesReviewFileIds: readonly string[] | null,
): Promise<ReadingPage> {
	const scanProgress = new Channel<ReviewWorkProgress>((progress) => {
		if (
			Number.isSafeInteger(progress?.completed) &&
			Number.isSafeInteger(progress.total) &&
			progress.total > 0 &&
			progress.completed >= 0 &&
			progress.completed <= progress.total
		)
			onFolderProgress(progress);
	});
	return decodeReadingPage(
		await invoke("reading_queue", {
			query: {
				order,
				all: true,
				groupCandidates: false,
				focusFileId,
				hiddenFileIds,
				seriesReviewFileIds,
			},
			scanFolder: true,
			scanProgress,
		}),
	);
}

export const readingReasonLabels = {
	preferred_tag: "선호 태그",
	followed_artist: "관심 작가",
	saved_artist: "보관한 작가",
	saved_tag: "보관 이력의 태그",
} satisfies Record<ReadingReason["kind"], string>;

export function reasonText(reason: ReadingReason): string {
	const label = `${readingReasonLabels[reason.kind]} · ${reason.value}`;
	return reason.works === 0 ? label : `${label} (${reason.works}작품)`;
}
