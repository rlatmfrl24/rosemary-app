import { invoke } from "@tauri-apps/api/core";

export interface CatalogItem {
	fileId: string;
	title: string;
	artists: string[];
	collection: string;
	format: string;
	fileState: string;
	retained: boolean;
	reviewDecision: string;
	reviewApplied: boolean;
}
export interface CatalogPage {
	items: CatalogItem[];
	total: number;
	revision: number;
}
export interface CatalogEntry extends CatalogItem {
	path: string;
	rootPath: string | null;
	fileSize: number | null;
	modifiedNs: string | null;
	manualTitle: string | null;
	tags: string[];
	sources: {
		provider: string;
		nativeId: string;
		originalTitle: string | null;
		japaneseTitle: string | null;
	}[];
}
export interface ViewerSettings {
	path: string;
	exists: boolean;
}
const bad = () => new Error("앱의 응답 형식을 확인할 수 없습니다.");
export function record(x: unknown): Record<string, unknown> {
	if (!x || typeof x !== "object" || Array.isArray(x)) throw bad();
	return x as Record<string, unknown>;
}
export function str(x: unknown): string {
	if (typeof x !== "string") throw bad();
	return x;
}
export function num(x: unknown): number {
	if (typeof x !== "number" || !Number.isSafeInteger(x) || x < 0) throw bad();
	return x;
}
export function bool(x: unknown): boolean {
	if (typeof x !== "boolean") throw bad();
	return x;
}
function strings(x: unknown): string[] {
	if (!Array.isArray(x)) throw bad();
	return x.map(str);
}
export function array(x: unknown): unknown[] {
	if (!Array.isArray(x)) throw bad();
	return x;
}
export const nullable = (x: unknown) => (x === null ? null : str(x));
export function decodeCatalogItem(x: unknown): CatalogItem {
	const r = record(x);
	return {
		fileId: str(r.fileId),
		title: str(r.title),
		artists: strings(r.artists),
		collection: str(r.collection),
		format: str(r.format),
		fileState: str(r.fileState),
		retained: bool(r.retained),
		reviewDecision: str(r.reviewDecision),
		reviewApplied: bool(r.reviewApplied),
	};
}
export function decodeCatalogPage(x: unknown): CatalogPage {
	const r = record(x);
	return {
		items: array(r.items).map(decodeCatalogItem),
		total: num(r.total),
		revision: num(r.revision),
	};
}
function viewer(x: unknown): ViewerSettings {
	const r = record(x);
	return { path: str(r.path), exists: bool(r.exists) };
}
export const loadViewerSettings = async () =>
	viewer(await invoke<unknown>("library_viewer_settings"));
export async function queryCatalog(
	text: string,
	collection: string,
	offset: number,
	review = "all",
	group?: { kind: "artist" | "series"; id: string },
	favoritesOnly = false,
): Promise<CatalogPage> {
	return decodeCatalogPage(
		await invoke<unknown>("catalog_query", {
			query: {
				text,
				collection,
				offset,
				limit: 50,
				favoritesOnly,
				review,
				artist: group?.kind === "artist" ? group.id : null,
				series: group?.kind === "series" ? group.id : null,
			},
		}),
	);
}
export function decodeCatalogEntry(x: unknown): CatalogEntry {
	const r = record(x);
	return {
		...decodeCatalogItem(x),
		path: str(r.path),
		rootPath: nullable(r.rootPath),
		fileSize: r.fileSize === null ? null : num(r.fileSize),
		modifiedNs: nullable(r.modifiedNs),
		manualTitle: nullable(r.manualTitle),
		tags: strings(r.tags),
		sources: array(r.sources).map((x) => {
			const s = record(x);
			return {
				provider: str(s.provider),
				nativeId: str(s.nativeId),
				originalTitle: nullable(s.originalTitle),
				japaneseTitle: nullable(s.japaneseTitle),
			};
		}),
	};
}
export async function loadDetail(fileId: string): Promise<CatalogEntry> {
	return decodeCatalogEntry(
		await invoke<unknown>("catalog_detail", { fileId }),
	);
}
export async function chooseViewer(): Promise<ViewerSettings | null> {
	const x = await invoke<unknown>("library_choose_viewer");
	return x === null ? null : viewer(x);
}
export async function openFile(fileId: string): Promise<void> {
	const r = record(await invoke<unknown>("library_open_file", { fileId }));
	str(r.fileId);
	num(r.processId);
}
export async function archiveThumbnail(fileId: string): Promise<Blob | null> {
	const bytes = await invoke<ArrayBuffer>("library_archive_thumbnail", {
		fileId,
	});
	return bytes instanceof ArrayBuffer && bytes.byteLength > 0
		? new Blob([bytes], { type: "image/png" })
		: null;
}
export const errorText = (error: unknown) =>
	error instanceof Error ? error.message : String(error);
export function displayPath(path: string): string {
	if (path.startsWith("\\\\?\\UNC\\")) return `\\\\${path.slice(8)}`;
	return path.startsWith("\\\\?\\") ? path.slice(4) : path;
}
export const collectionLabels: Record<string, string> = {
	all: "전체 장서",
	new: "신작",
	store: "일반 보관",
	favorite: "특별 보관",
	"favorite-artist": "작가 보관",
	inactive: "이동·삭제 기록",
};
export const stateLabels: Record<string, string> = {
	deleted: "영구삭제 완료",
	available: "열기 가능",
	missing: "파일 없음",
	conflict: "확인 필요",
	unverified: "다시 가져오기 필요",
	source_removed: "기존 앱에서 삭제",
	source_moved: "기존 앱에서 이동",
};
