import { invoke } from "@tauri-apps/api/core";

export interface CatalogOverview {
	catalogId: string;
	schemaVersion: number;
	works: number;
	editions: number;
	files: number;
	sourceGalleries: number;
}

export interface CatalogStatus {
	path: string;
	catalog: CatalogOverview;
	deletionError: string | null;
}

const isRecord = (value: unknown): value is Record<string, unknown> =>
	typeof value === "object" && value !== null;

export async function loadCatalog(): Promise<CatalogStatus> {
	const value = await invoke<unknown>("catalog_overview");
	if (
		!isRecord(value) ||
		typeof value.path !== "string" ||
		(value.deletionError !== null && typeof value.deletionError !== "string") ||
		!isRecord(value.catalog)
	) {
		throw new Error("카탈로그 응답 형식이 올바르지 않습니다.");
	}
	const catalog = value.catalog;
	if (
		typeof catalog.catalogId !== "string" ||
		!/^[0-9a-f]{32}$/.test(catalog.catalogId) ||
		!["schemaVersion", "works", "editions", "files", "sourceGalleries"].every(
			(key) =>
				typeof catalog[key] === "number" &&
				Number.isSafeInteger(catalog[key]) &&
				catalog[key] >= 0,
		)
	) {
		throw new Error("카탈로그 응답 값을 확인할 수 없습니다.");
	}
	return {
		path: value.path,
		catalog: catalog as unknown as CatalogOverview,
		deletionError: value.deletionError,
	};
}
