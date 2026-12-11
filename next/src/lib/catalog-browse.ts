import { invoke } from "@tauri-apps/api/core";
import type { GroupFilter } from "./curation";
import {
	array,
	type CatalogItem,
	decodeCatalogItem,
	num,
	record,
} from "./library";
import { decodeRecommendation, type ReadingRecommendation } from "./reading";

export const CATALOG_WINDOW = 50;
export type CatalogOrder = "title" | "registered" | "personalized";
export type BookCardItem = CatalogItem & {
	recommendation?: ReadingRecommendation;
	preferredArtists?: string[];
	tags?: string[];
};

export interface CatalogBrowseFilter {
	text: string;
	collection: string;
	favoritesOnly: boolean;
	group: GroupFilter | null;
	order: CatalogOrder;
}

export interface CatalogBrowsePage {
	items: BookCardItem[];
	total: number;
	offset: number;
	revision: number;
	anchorIndex: number | null;
	selectedIndex: number | null;
	selectedRecommendation?: ReadingRecommendation;
}

export async function browseCatalog(
	filter: CatalogBrowseFilter,
	offset: number,
	anchorFileId: string | null = null,
	selectedFileId: string | null = null,
): Promise<CatalogBrowsePage> {
	const result = record(
		await invoke("catalog_browse", {
			query: {
				filter: {
					text: filter.text,
					collection: filter.collection,
					favoritesOnly: filter.favoritesOnly,
					offset,
					artist: filter.group?.kind === "artist" ? filter.group.id : null,
					series: filter.group?.kind === "series" ? filter.group.id : null,
				},
				order: filter.order,
				anchorFileId,
				selectedFileId,
			},
		}),
	);
	const items = array(result.items).map((item) => {
		const row = record(item);
		return {
			...decodeCatalogItem(row.entry),
			recommendation:
				row.recommendation === null
					? undefined
					: decodeRecommendation(row.recommendation, undefined, true),
		};
	});
	const page = {
		items,
		total: num(result.total),
		offset: num(result.offset),
		revision: num(result.revision),
		anchorIndex: result.anchorIndex === null ? null : num(result.anchorIndex),
		selectedIndex:
			result.selectedIndex === null ? null : num(result.selectedIndex),
		selectedRecommendation:
			result.selectedRecommendation === null
				? undefined
				: decodeRecommendation(result.selectedRecommendation, undefined, true),
	};
	if (
		page.offset % CATALOG_WINDOW ||
		page.offset > page.total ||
		items.length !== Math.min(CATALOG_WINDOW, page.total - page.offset) ||
		new Set(items.map((item) => item.fileId)).size !== items.length ||
		[page.anchorIndex, page.selectedIndex].some(
			(index) => index !== null && index >= page.total,
		)
	) {
		throw new Error("장서 목록의 조회 범위를 확인할 수 없습니다.");
	}
	return page;
}

export function windowOffset(index: number) {
	return Math.floor(index / CATALOG_WINDOW) * CATALOG_WINDOW;
}
