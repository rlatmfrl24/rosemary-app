import { invoke } from "@tauri-apps/api/core";
import { array, bool, nullable, num, record, str } from "./library.ts";
import {
	decodeQuickBook,
	decodeQuickDetails,
	type QuickBook,
} from "./quick-curation.ts";

export type ReviewPhase = "duplicates" | "revisions" | "series" | "summary";
export type DraftDecision =
	| { type: "keep"; fileId: string }
	| {
			type: "keepSeparate" | "referRevision" | "hold" | "enroll" | "skipSeries";
	  };
export interface ReviewCandidate {
	id: string;
	phase: ReviewPhase;
	books: QuickBook[];
	filenames: Record<string, string>;
	reason: string;
	seriesName: string | null;
	memberFileId: string | null;
	eligible: boolean;
	decision: DraftDecision | null;
}
export interface ReviewSession {
	id: string;
	version: number;
	status: "draft" | "approved" | "complete";
	executionId: string | null;
	phase: ReviewPhase;
	index: number;
	candidateId: string | null;
	pageIndex: number;
	differencesOnly: boolean;
	scope: QuickBook[];
	excludedFileIds: string[];
	artistFileIds: string[];
	candidates: ReviewCandidate[];
}
function choice<const T extends string>(
	value: unknown,
	choices: readonly T[],
): T {
	const text = str(value);
	const result = choices.find((option) => option === text);
	if (!result) throw Error("검수 응답을 확인할 수 없습니다.");
	return result;
}
const phase = (x: unknown) =>
	choice(x, ["duplicates", "revisions", "series", "summary"] as const);
function candidate(value: unknown): ReviewCandidate {
	const r = record(value);
	let decision: DraftDecision | null = null;
	if (r.decision !== null) {
		const d = record(r.decision);
		const type = choice(d.type, [
			"keep",
			"keepSeparate",
			"referRevision",
			"hold",
			"enroll",
			"skipSeries",
		] as const);
		decision = type === "keep" ? { type, fileId: str(d.fileId) } : { type };
	}
	return {
		id: str(r.id),
		phase: phase(r.phase),
		books: array(r.books).map(decodeQuickBook),
		filenames: Object.fromEntries(
			Object.entries(record(r.filenames ?? {})).map(([id, value]) => [
				id,
				str(value),
			]),
		),
		reason: str(r.reason),
		seriesName: nullable(r.seriesName),
		memberFileId: nullable(r.memberFileId),
		eligible: bool(r.eligible),
		decision,
	};
}
export function decodeReviewSession(value: unknown): ReviewSession {
	const r = record(value);
	return {
		id: str(r.id),
		version: num(r.version),
		status: choice(r.status, ["draft", "approved", "complete"] as const),
		executionId: nullable(r.executionId),
		phase: phase(r.phase),
		index: num(r.index),
		candidateId: nullable(r.candidateId),
		pageIndex: num(r.pageIndex),
		differencesOnly: bool(r.differencesOnly),
		scope: array(r.scope).map(decodeQuickBook),
		artistFileIds: array(r.artistFileIds ?? []).map(str),
		excludedFileIds: array(r.excludedFileIds).map(str),
		candidates: array(r.candidates).map(candidate),
	};
}
export const hasUnfinishedReview = async () =>
	bool(await invoke("has_unfinished_review"));
export async function activeReviewSession() {
	const value = await invoke("review_session_active");
	return value === null ? null : decodeReviewSession(value);
}
export async function startReviewSession(
	expectedRevision: number,
	excludedFileIds: string[],
	displayedFileIds: string[],
	previous?: ReviewSession | null,
) {
	return decodeReviewSession(
		await invoke("review_session_start", {
			expectedRevision,
			excludedFileIds,
			displayedFileIds,
			previous: previous ? [previous.id, previous.version] : null,
		}),
	);
}
export async function setReviewCursor(
	id: string,
	version: number,
	phase: ReviewPhase,
	index: number,
	candidateId: string | null,
	pageIndex: number,
	differencesOnly: boolean,
) {
	return decodeReviewSession(
		await invoke("review_session_cursor", {
			id,
			version,
			phase,
			index,
			candidateId,
			pageIndex,
			differencesOnly,
		}),
	);
}
export async function reviewSessionDetail(
	id: string,
	version: number,
	candidateId: string,
) {
	const r = record(
		await invoke("review_session_detail", { id, version, candidateId }),
	);
	return {
		candidate: candidate(r.candidate),
		token: str(r.token),
		details: decodeQuickDetails(r.details),
	};
}
export type ReviewDetail = Awaited<ReturnType<typeof reviewSessionDetail>>;
export async function decideReviewCandidate(
	id: string,
	version: number,
	candidateId: string,
	evidenceToken: string,
	decision: DraftDecision | null,
) {
	return decodeReviewSession(
		await invoke("review_session_decide", {
			id,
			version,
			candidateId,
			evidenceToken,
			decision,
		}),
	);
}
export const acknowledgeReviewSession = (id: string, version: number) =>
	invoke<void>("review_session_acknowledge", { id, version });

export const cancelReviewSession = (id: string, version: number) =>
	invoke<void>("review_session_cancel", { id, version });

export function decodeReviewExecution(value: unknown) {
	const r = record(value);
	return {
		id: str(r.id),
		sessionId: str(r.sessionId),
		version: num(r.version),
		state: choice(r.state, [
			"prepared",
			"running",
			"partial",
			"completed",
		] as const),
		items: array(r.items).map((value) => {
			const i = record(value);
			return {
				key: str(i.key),
				candidateId: str(i.candidateId),
				kind: choice(i.kind, [
					"retain",
					"trash",
					"keep",
					"series",
					"relation",
					"defer",
					"rereview",
				] as const),
				fileId: str(i.fileId),
				title: str(i.title),
				sourcePath: str(i.sourcePath),
				targetPath: nullable(i.targetPath),
				detail: str(i.detail),
				keeperId: nullable(i.keeperId ?? null),
				seriesName: nullable(i.seriesName ?? null),
				replacedTitle: nullable(i.replacedTitle ?? null),
				position: i.position == null ? null : num(i.position),
				status: choice(i.status, [
					"pending",
					"completed",
					"deferred",
					"rereview",
					"failed",
				] as const),
				error: nullable(i.error),
			};
		}),
	};
}
export type ReviewExecution = ReturnType<typeof decodeReviewExecution>;
export type ReviewExecutionItem = ReviewExecution["items"][number];
export const prepareReviewExecution = async (
	sessionId: string,
	version: number,
) =>
	decodeReviewExecution(
		await invoke("prepare_review_execution", { sessionId, version }),
	);
export const approveReviewExecution = async (previewId: string) =>
	decodeReviewExecution(
		await invoke("approve_review_execution", { previewId }),
	);
export const resumeReviewExecution = async (previewId: string) =>
	decodeReviewExecution(await invoke("resume_review_execution", { previewId }));
export const getReviewExecution = async (previewId: string) =>
	decodeReviewExecution(await invoke("review_execution", { previewId }));
export type ScreeningOrder = "personalized" | "registered" | "title";
export interface ScreeningPosition {
	anchorFileId: string | null;
	anchorFocused: boolean;
	sortOrder: ScreeningOrder;
}
export async function setArtistDestination(fileId: string, enabled: boolean) {
	return array(
		await invoke("set_review_artist_destination", { fileId, enabled }),
	).map(str);
}
export interface ReviewScreening extends ScreeningPosition {
	doubleClickTimeMs: number;
	artistFileIds: string[];
	excludedFileIds: string[];
	page: number;
}
let pendingPosition: Promise<void> = Promise.resolve();
export function saveScreeningPosition(position: ScreeningPosition) {
	const write = pendingPosition.then(() =>
		invoke<void>("save_review_screening_position", { ...position }),
	);
	pendingPosition = write.catch(() => {});
	return write;
}
export async function loadScreening(): Promise<ReviewScreening> {
	await pendingPosition;
	const r = record(await invoke("review_screening"));
	return {
		doubleClickTimeMs: num(r.doubleClickTimeMs ?? 500),
		artistFileIds: array(r.artistFileIds ?? []).map(str),
		excludedFileIds: array(r.excludedFileIds).map(str),
		page: num(r.page),
		anchorFileId: nullable(r.anchorFileId ?? null),
		anchorFocused: bool(r.anchorFocused ?? false),
		sortOrder: choice(r.sortOrder ?? "personalized", [
			"personalized",
			"registered",
			"title",
		] as const),
	};
}
export const refreshReviewSession = async (id: string, version: number) =>
	decodeReviewSession(await invoke("review_session_refresh", { id, version }));
