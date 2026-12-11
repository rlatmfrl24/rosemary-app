import { invoke } from "@tauri-apps/api/core";
import { array, bool, nullable, num, record, str } from "./library.ts";

export interface RecoverySummary {
	id: string;
	state: string;
	backupPath: string;
	catalogId: string;
	total: number;
	unchanged: number;
	verified: number;
	needsConfirmation: number;
	missing: number;
	selected: number;
	currentReviews: number;
	backupReviews: number;
	scanIssues: string[];
}
export interface RecoveryCandidate {
	id: string;
	path: string;
	root: string;
	size: number;
	evidence: string;
	verified: boolean;
}
export interface RecoveryRecord {
	fileId: string;
	title: string;
	oldPath: string;
	status: string;
	candidates: RecoveryCandidate[];
	selected: string | null;
}
export interface RecoveryPage {
	summary: RecoverySummary;
	items: RecoveryRecord[];
	total: number;
	offset: number;
}
export function decodeRecoverySummary(x: unknown): RecoverySummary {
	const r = record(x);
	const s = {
		id: str(r.id),
		state: str(r.state),
		backupPath: str(r.backupPath),
		catalogId: str(r.catalogId),
		total: num(r.total),
		unchanged: num(r.unchanged),
		verified: num(r.verified),
		needsConfirmation: num(r.needsConfirmation),
		missing: num(r.missing),
		selected: num(r.selected),
		currentReviews: num(r.currentReviews),
		backupReviews: num(r.backupReviews),
		scanIssues: array(r.scanIssues).map(str),
	};
	if (
		s.selected > s.total ||
		!["prepared", "applying", "applied"].includes(s.state)
	)
		throw new Error("복원 요약이 올바르지 않습니다.");
	return s;
}
function recoveryRecord(x: unknown): RecoveryRecord {
	const r = record(x);
	const candidates = array(r.candidates).map((x) => {
		const c = record(x);
		return {
			id: str(c.id),
			path: str(c.path),
			root: str(c.root),
			size: num(c.size),
			evidence: str(c.evidence),
			verified: bool(c.verified),
		};
	});
	const selected = nullable(r.selected);
	if (selected !== null && !candidates.some((c) => c.id === selected))
		throw new Error("복원 후보와 선택 정보가 일치하지 않습니다.");
	return {
		fileId: str(r.fileId),
		title: str(r.title),
		oldPath: str(r.oldPath),
		status: str(r.status),
		candidates,
		selected,
	};
}
export function decodeRecoveryPage(x: unknown): RecoveryPage {
	const r = record(x);
	return {
		summary: decodeRecoverySummary(r.summary),
		items: array(r.items).map(recoveryRecord),
		total: num(r.total),
		offset: num(r.offset),
	};
}
export async function recoverySetup() {
	const r = record(await invoke<unknown>("library_recovery_setup"));
	return {
		roots: array(r.roots).map(str),
		recent: array(r.recent).map(decodeRecoverySummary),
	};
}
export async function createBackup() {
	const r = record(await invoke<unknown>("library_create_backup"));
	return {
		path: str(r.path),
		files: num(r.files),
		catalogId: str(r.catalogId),
	};
}
export async function chooseRecoveryPath(
	kind: "folder" | "backup" | "archive",
) {
	return nullable(
		await invoke<unknown>("library_choose_recovery_path", { kind }),
	);
}
export async function offerRecoveryFile(
	id: string,
	fileId: string,
	path: string,
) {
	return recoveryRecord(
		await invoke<unknown>("library_offer_recovery_file", { id, fileId, path }),
	);
}
export async function prepareRecovery(backup: string, roots: string[]) {
	return decodeRecoverySummary(
		await invoke<unknown>("library_prepare_recovery", { backup, roots }),
	);
}
export async function recoveryPage(id: string, offset = 0) {
	return decodeRecoveryPage(
		await invoke<unknown>("library_recovery_page", { id, offset }),
	);
}
export async function chooseCandidate(
	id: string,
	fileId: string,
	candidateId: string | null,
) {
	return recoveryRecord(
		await invoke<unknown>("library_choose_recovery_candidate", {
			id,
			fileId,
			candidateId,
		}),
	);
}
export async function openCandidate(
	id: string,
	fileId: string,
	candidateId: string,
) {
	await invoke("library_open_recovery_candidate", { id, fileId, candidateId });
}
export async function applyRecovery(id: string) {
	return decodeRecoverySummary(
		await invoke<unknown>("library_apply_recovery", { id }),
	);
}
