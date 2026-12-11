import { invoke } from "@tauri-apps/api/core";
import { array, bool, nullable, num, record, str } from "./library.ts";

export interface ReviewRecord {
	fileId: string;
	title: string;
	decision: string;
	version: number;
	applied: boolean;
	fileState: string;
}
export interface RetentionItem {
	id: string;
	fileId: string;
	title: string;
	sourcePath: string;
	targetPath: string;
	phase: string;
	error: string | null;
	resolution: string | null;
}
export interface RetentionBatch {
	artistRetention: boolean;
	id: string;
	state: string;
	rootPath: string;
	items: RetentionItem[];
	issues: { fileId: string; title: string; path: string; message: string }[];
	completed: number;
	relinked: number;
	pending: number;
}
export interface ReviewSetup {
	queue: ReviewRecord[];
	storage: { path: string | null };
	recent: RetentionBatch[];
}
function review(x: unknown): ReviewRecord {
	const r = record(x);
	return {
		fileId: str(r.fileId),
		title: str(r.title),
		decision: str(r.decision),
		version: num(r.version),
		applied: bool(r.applied),
		fileState: str(r.fileState),
	};
}
export function decodeRetention(x: unknown): RetentionBatch {
	const r = record(x);
	const items = array(r.items).map((x) => {
		const i = record(x);
		return {
			id: str(i.id),
			fileId: str(i.fileId),
			title: str(i.title),
			sourcePath: str(i.sourcePath),
			targetPath: str(i.targetPath),
			phase: str(i.phase),
			error: nullable(i.error),
			resolution: nullable(i.resolution),
		};
	});
	const completed = num(r.completed);
	const relinked = num(r.relinked);
	const pending = num(r.pending);
	if (
		completed + relinked + pending !== items.length ||
		items.filter((i) => i.phase === "done").length !== completed ||
		items.filter((i) => i.phase === "relinked").length !== relinked
	)
		throw new Error("보관 결과의 개수가 일치하지 않습니다.");
	return {
		id: str(r.id),
		state: str(r.state),
		rootPath: str(r.rootPath),
		artistRetention: bool(r.artistRetention),
		items,
		issues: array(r.issues).map((x) => {
			const i = record(x);
			return {
				fileId: str(i.fileId),
				title: str(i.title),
				path: str(i.path),
				message: str(i.message),
			};
		}),
		completed,
		relinked,
		pending,
	};
}
function storage(x: unknown) {
	return { path: nullable(record(x).path) };
}
export async function loadReviewSetup(): Promise<ReviewSetup> {
	const r = record(await invoke<unknown>("library_review_setup"));
	return {
		queue: array(r.queue).map(review),
		storage: storage(r.storage),
		recent: array(r.recent).map(decodeRetention),
	};
}
export interface NewArchiveDeletion {
	fileId: string;
	title: string;
	path: string;
	fingerprint: string;
}
export interface ArchiveDeletionReceipt {
	previousRevision: number;
	revision: number;
}
export function canDeleteNewArchive(item: {
	collection: string;
	reviewDecision: string;
	fileState: string;
	format: string;
}) {
	return (
		item.collection === "new" &&
		item.reviewDecision === "unreviewed" &&
		item.fileState === "available" &&
		["zip", "rar", "7z", "cbz", "cbr", "cb7"].includes(
			item.format.toLowerCase(),
		)
	);
}
export async function prepareNewArchiveDeletion(
	fileId: string,
): Promise<NewArchiveDeletion> {
	return decodeArchiveConfirmation(
		await invoke("library_prepare_new_archive_deletion", { fileId }),
		fileId,
	);
}
export function decodeArchiveConfirmation(
	value: unknown,
	fileId: string,
): NewArchiveDeletion {
	const r = record(value);
	const confirmation = {
		fileId: str(r.fileId),
		title: str(r.title),
		path: str(r.path),
		fingerprint: str(r.fingerprint),
	};
	if (
		confirmation.fileId !== fileId ||
		!confirmation.path ||
		!/^[a-f0-9]{64}$/i.test(confirmation.fingerprint)
	)
		throw Error("삭제할 파일을 확인할 수 없습니다.");
	return confirmation;
}
export async function deleteNewArchive({
	fileId,
	fingerprint,
}: NewArchiveDeletion) {
	return decodeArchiveReceipt(
		await invoke("library_delete_new_archive", { fileId, fingerprint }),
	);
}
export function decodeArchiveReceipt(value: unknown): ArchiveDeletionReceipt {
	const r = record(value);
	const receipt = {
		previousRevision: num(r.previousRevision),
		revision: num(r.revision),
	};
	if (receipt.revision < receipt.previousRevision)
		throw Error("파일 작업 결과를 확인할 수 없습니다.");
	return receipt;
}
export async function setStorage(path: string) {
	return storage(await invoke<unknown>("library_set_storage", { path }));
}
export async function chooseStorage() {
	const value = await invoke<unknown>("library_choose_storage");
	return value === null ? null : storage(value);
}
export async function prepareRetention(fileIds: string[]) {
	return decodeRetention(
		await invoke<unknown>("library_prepare_retention", { fileIds }),
	);
}
export async function prepareArtistRetention(fileId: string) {
	return decodeRetention(
		await invoke("library_prepare_artist_retention", { fileId }),
	);
}
export async function prepareRemainingRetention(
	revision: number,
	hiddenFileIds: readonly string[],
	displayedFileIds: readonly string[],
) {
	return decodeRetention(
		await invoke("library_prepare_remaining_retention", {
			revision,
			hiddenFileIds,
			displayedFileIds,
		}),
	);
}
export async function applyRetention(batchId: string) {
	return decodeRetention(
		await invoke<unknown>("library_apply_retention", { batchId }),
	);
}
export async function retentionStatus(batchId: string) {
	return decodeRetention(
		await invoke<unknown>("library_retention_status", { batchId }),
	);
}
export const reviewLabels: Record<string, string> = {
	unreviewed: "미검토",
	keep: "보관 대기",
	discard: "삭제 후보",
	clear: "미검토",
	applied: "보관 완료",
};
