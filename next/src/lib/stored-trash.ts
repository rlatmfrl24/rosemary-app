import { invoke } from "@tauri-apps/api/core";
import {
	array,
	bool,
	type CatalogItem,
	nullable,
	num,
	record,
	str,
} from "./library";
import {
	decodeArchiveConfirmation,
	decodeArchiveReceipt,
	type NewArchiveDeletion,
} from "./review";

export type StoredArchiveAction = "trash" | "purge";
export type StoredConfirmation = NewArchiveDeletion & {
	action: StoredArchiveAction;
};
const phases = ["moving", "held", "restoring", "purging"] as const;
export interface StoredTrashItem {
	fileId: string;
	operationId: string;
	title: string;
	originalPath: string;
	movedAt: number | null;
	expiresAt: number | null;
	phase: (typeof phases)[number];
	held: boolean;
	problem: string | null;
}

export function canManageStoredArchive(
	item: Pick<CatalogItem, "collection" | "fileState" | "format">,
) {
	return (
		["store", "favorite", "favorite-artist"].includes(item.collection) &&
		item.fileState === "available" &&
		["zip", "rar", "7z", "cbz", "cbr", "cb7"].includes(
			item.format.toLowerCase(),
		)
	);
}

export async function prepareStoredArchive(
	fileId: string,
	action: StoredArchiveAction,
): Promise<StoredConfirmation> {
	return {
		...decodeArchiveConfirmation(
			await invoke("stored_trash_prepare", { fileId, action }),
			fileId,
		),
		action,
	};
}

export async function applyStoredArchive({
	fileId,
	action,
	fingerprint,
}: StoredConfirmation) {
	return decodeArchiveReceipt(
		await invoke("stored_trash_apply", { fileId, action, fingerprint }),
	);
}

export async function restoreStoredArchive({
	fileId,
	operationId,
}: StoredTrashItem) {
	return decodeArchiveReceipt(
		await invoke("stored_trash_restore", { fileId, operationId }),
	);
}

export async function loadStoredTrash(offset: number) {
	const page = record(await invoke("stored_trash_list", { offset }));
	const items = array(page.items).map((value): StoredTrashItem => {
		const r = record(value);
		const phase = str(r.phase) as StoredTrashItem["phase"];
		const operationId = str(r.operationId);
		if (!phases.includes(phase) || !/^[a-f0-9]{32}$/i.test(operationId))
			throw Error("휴지통 작업 상태를 확인할 수 없습니다.");
		return {
			fileId: str(r.fileId),
			operationId,
			title: str(r.title),
			originalPath: str(r.originalPath),
			movedAt: r.movedAt === null ? null : num(r.movedAt),
			expiresAt: r.expiresAt === null ? null : num(r.expiresAt),
			phase,
			held: bool(r.held),
			problem: nullable(r.problem),
		};
	});
	return { items, total: num(page.total), offset: num(page.offset) };
}
