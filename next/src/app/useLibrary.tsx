import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
	type BookCardItem,
	browseCatalog,
	type CatalogBrowseFilter,
	type CatalogBrowsePage,
	type CatalogOrder,
	windowOffset,
} from "../lib/catalog-browse";
import type { GroupFilter } from "../lib/curation";
import { LatestRequest } from "../lib/latest-request";
import {
	type CatalogEntry,
	type CatalogItem,
	type CatalogPage,
	errorText,
	loadDetail,
	openFile,
} from "../lib/library";
import {
	type ReadingItem,
	type ReadingPage,
	type ReadingProfile,
	type ReviewWorkProgress,
	readingQueue,
} from "../lib/reading";

type BrowseItem = BookCardItem;
export type CatalogPosition = { index: number; inset: number };
type BrowsePage = Omit<CatalogPage, "items"> & {
	items: BrowseItem[];
	profile?: ReadingProfile;
	reviewCases?: ReadingPage["reviewCases"];
	quickOptions?: ReadingPage["quickOptions"];
	unavailable?: number;
	folderWarning?: string;
	focused?: BrowseItem | null;
	anchoredRecommendation?: {
		fileId: string;
		value: BookCardItem["recommendation"];
	};
	thumbnailRevision?: number;
};
function readingItem({
	entry,
	score,
	reasons,
	tags,
	preferredArtists,
}: ReadingItem): BrowseItem {
	return {
		...entry,
		tags,
		preferredArtists,
		recommendation: { score, reasons },
	};
}

export function useLibrary({
	revision,
	queryRevision = revision,
	onReviewed,
	onReviewSaved,
	group,
	mode,
	active,
	onClearGroup,
	includeHiddenInReadingQueue = false,
}: {
	revision: number;
	queryRevision?: number;
	onReviewed: () => void;
	onReviewSaved: () => void;
	group: GroupFilter | null;
	mode: "review" | "library";
	active: boolean;
	onClearGroup: () => void;
	includeHiddenInReadingQueue?: boolean;
}) {
	const [text, setText] = useState("");
	const reading = mode === "review";
	const [favoritesOnly, setFavoritesOnly] = useState(false);
	const [readingOrder, setReadingOrder] = useState("personalized");
	const [hiddenFileIds, setHiddenFileIds] = useState<string[]>([]);
	const [seriesReviewFileIds, setSeriesReviewFileIds] = useState<
		string[] | null
	>(null);
	useEffect(() => {
		if (!active) setSeriesReviewFileIds(null);
	}, [active]);
	const latestHiddenFileIds = useRef(hiddenFileIds);
	latestHiddenFileIds.current = hiddenFileIds;
	const [readingReload, setReadingReload] = useState({
		id: 0,
		revealHidden: false,
	});
	const handledReadingReload = useRef(0);
	const [showThumbnails, setShowThumbnails] = useState(true);
	const [catalogGrid, setCatalogGrid] = useState(false);
	const [collection, setCollection] = useState("all");
	const [catalogOrder, setCatalogOrder] = useState<CatalogOrder>("title");
	const [catalogRows, setCatalogRows] = useState<
		ReadonlyMap<number, BrowseItem>
	>(new Map());
	const catalogRowsRef = useRef(catalogRows);
	catalogRowsRef.current = catalogRows;
	const position = useRef<CatalogPosition>({ index: 0, inset: 0 });
	const [catalogRestore, setCatalogRestore] = useState<CatalogPosition>(
		position.current,
	);
	const [catalogRefresh, setCatalogRefresh] = useState(0);
	const latestCatalogRefresh = useRef(catalogRefresh);
	latestCatalogRefresh.current = catalogRefresh;
	const windowTicket = useRef(0);
	const windowPending = useRef(false);
	const [windowLoading, setWindowLoading] = useState(false);
	const [windowError, setWindowError] = useState("");
	const [composing, setComposing] = useState(false);
	const composition = useRef(false);
	const [page, setPage] = useState<BrowsePage | null>(null);
	const pageRef = useRef(page);
	pageRef.current = page;
	const [loading, setLoading] = useState(true);
	const latestLoading = useRef(loading);
	latestLoading.current = loading;
	const [folderProgress, setFolderProgress] =
		useState<ReviewWorkProgress | null>(null);
	const [error, setError] = useState("");
	const [notice, setNotice] = useState("");
	const [detail, setDetail] = useState<CatalogEntry | null>(null);
	const [selected, setSelected] = useState("");
	const [detailOpen, setDetailOpen] = useState(false);
	const [opening, setOpening] = useState(false);
	const requests = useRef(new LatestRequest());
	const currentSelection = useRef({ id: selected });
	currentSelection.current = { id: selected };
	const selectedPosition = useRef<{
		fileId: string;
		index: number;
		revision: number;
	} | null>(null);
	const detailSequence = useRef(0);
	const detailVersion = JSON.stringify([
		revision,
		reading ? null : page?.revision,
	]);
	const latestDetailVersion = useRef(detailVersion);
	latestDetailVersion.current = detailVersion;
	const latestQueryRevision = useRef(queryRevision);
	latestQueryRevision.current = queryRevision;
	const filter = useMemo<CatalogBrowseFilter>(
		() => ({
			text,
			collection,
			group,
			favoritesOnly,
			order: catalogOrder,
		}),
		[text, collection, group, favoritesOnly, catalogOrder],
	);
	const cancelWindows = useCallback(() => {
		windowTicket.current++;
		windowPending.current = false;
		setWindowLoading(false);
		setWindowError("");
	}, []);

	function invalidate(clearRows = true) {
		requests.current.invalidate();
		cancelWindows();
		detailSequence.current++;
		setSelected("");
		selectedPosition.current = null;
		setDetail(null);
		setLoading(true);
		setFolderProgress(null);
		if (clearRows) {
			setPage(null);
			setCatalogRows(new Map());
			position.current = { index: 0, inset: 0 };
			setCatalogRestore(position.current);
		}
	}

	useEffect(() => {
		if (!active || composing) return;
		const requestedRevision = queryRevision;
		const reloadingReading =
			reading && readingReload.id !== handledReadingReload.current;
		const revealHidden = reloadingReading && readingReload.revealHidden;
		cancelWindows();
		setLoading(true);
		setFolderProgress(null);
		setError("");
		const delay = reading ? 0 : 200;
		const timer = setTimeout(() => {
			const selectedAtStart = currentSelection.current.id;
			const before = position.current;
			const hidden =
				revealHidden || includeHiddenInReadingQueue
					? []
					: latestHiddenFileIds.current;
			void requests.current.run(
				(isCurrent): Promise<BrowsePage | CatalogBrowsePage> => {
					if (!reading)
						return browseCatalog(
							filter,
							windowOffset(before.index),
							catalogRowsRef.current.get(before.index)?.fileId ??
								(selectedAtStart || null),
							selectedAtStart || null,
						);
					return readingQueue(
						readingOrder,
						selectedAtStart || null,
						hidden,
						(progress) => {
							if (isCurrent()) setFolderProgress(progress);
						},
						seriesReviewFileIds,
					).then((p) => ({
						...p,
						thumbnailRevision: p.revision,
						focused: p.focused ? readingItem(p.focused) : null,
						items: p.items.map(readingItem),
					}));
				},
				(value) => {
					if (
						requestedRevision !== latestQueryRevision.current ||
						catalogRefresh !== latestCatalogRefresh.current
					)
						return;
					if ("anchorIndex" in value) {
						const index =
							value.anchorIndex ??
							Math.max(0, Math.min(before.index, value.total - 1));
						position.current = { index, inset: value.total ? before.inset : 0 };
						setCatalogRestore(position.current);
						setCatalogRows(
							new Map(value.items.map((item, i) => [value.offset + i, item])),
						);
						if (
							selectedAtStart &&
							selectedAtStart === currentSelection.current.id
						) {
							if (value.selectedIndex === null) {
								const next = value.items[index - value.offset];
								setSelected(next?.fileId ?? "");
								selectedPosition.current = next
									? { fileId: next.fileId, index, revision: value.revision }
									: null;
								setDetailOpen(false);
							} else {
								selectedPosition.current = {
									fileId: selectedAtStart,
									index: value.selectedIndex,
									revision: value.revision,
								};
							}
						}
						setPage({
							...value,
							thumbnailRevision: value.revision,
							anchoredRecommendation: {
								fileId: selectedAtStart,
								value: value.selectedRecommendation,
							},
						});
					} else {
						if (reloadingReading)
							handledReadingReload.current = readingReload.id;
						if (revealHidden && value.folderWarning && pageRef.current) {
							setPage({
								...pageRef.current,
								folderWarning: value.folderWarning,
							});
							setFolderProgress(null);
							setLoading(false);
							return;
						}
						if (revealHidden && !value.folderWarning) setHiddenFileIds([]);
						setPage(value);
						setFolderProgress((progress) =>
							progress?.completed === progress?.total ? progress : null,
						);
						setSelected((current) =>
							value.items.some((i) => i.fileId === current) ||
							value.focused?.fileId === current
								? current
								: (value.items[0]?.fileId ?? ""),
						);
					}
					setLoading(false);
				},
				(e) => {
					if (requestedRevision !== latestQueryRevision.current) return;
					const message = errorText(e);
					if (reloadingReading && pageRef.current) {
						setPage({ ...pageRef.current, folderWarning: message });
					} else {
						setError(message);
						if (reading) setPage(null);
					}
					if (reloadingReading) handledReadingReload.current = readingReload.id;
					setFolderProgress(null);
					setLoading(false);
				},
			);
		}, delay);
		return () => {
			clearTimeout(timer);
			windowTicket.current++;
			windowPending.current = false;
			requests.current.invalidate();
		};
	}, [
		composing,
		queryRevision,
		reading,
		readingOrder,
		readingReload,
		includeHiddenInReadingQueue,
		seriesReviewFileIds,
		active,
		filter,
		cancelWindows,
		catalogRefresh,
	]);

	function rememberCatalogPosition(next: CatalogPosition) {
		position.current = next;
	}

	const loadCatalogRange = useCallback(
		(start: number, end: number, retry = false) => {
			const current = pageRef.current;
			if (
				reading ||
				!active ||
				latestLoading.current ||
				!current ||
				windowPending.current ||
				(windowError && !retry)
			)
				return;
			const rows = catalogRowsRef.current;
			const target = Math.max(0, start);
			const stopAt = Math.min(current.total, end);
			let index = target;
			while (index < stopAt && rows.has(index)) index++;
			if (index >= stopAt) return;
			const offset = windowOffset(index);
			const ticket = ++windowTicket.current;
			windowPending.current = true;
			setWindowError("");
			setWindowLoading(true);
			void browseCatalog(filter, offset)
				.then(
					(next) => {
						if (windowTicket.current !== ticket) return;
						if (
							next.revision !== pageRef.current?.revision ||
							next.offset !== offset
						) {
							setCatalogRefresh((value) => value + 1);
							return;
						}
						setCatalogRows((previous) => {
							const merged = new Map(previous);
							for (const [index, row] of next.items.entries())
								merged.set(offset + index, row);
							return merged;
						});
					},
					(e) => {
						if (windowTicket.current === ticket) setWindowError(errorText(e));
					},
				)
				.finally(() => {
					if (windowTicket.current !== ticket) return;
					windowPending.current = false;
					setWindowLoading(false);
				});
		},
		[reading, active, windowError, filter],
	);

	const select = useCallback(
		(item: Pick<CatalogItem, "fileId">, showDetails = true, index?: number) => {
			if (showDetails) setDetailOpen(true);
			setSelected(item.fileId);
			setError("");
			const version = pageRef.current?.revision;
			if (index !== undefined && version !== undefined) {
				selectedPosition.current = {
					fileId: item.fileId,
					index,
					revision: version,
				};
			}
		},
		[],
	);
	const shouldLoadDetail = active && (reading || !catalogGrid || detailOpen);
	useEffect(() => {
		if (!shouldLoadDetail || !selected) return;
		const ticket = ++detailSequence.current;
		const requestedVersion = detailVersion;
		setDetail((current) => (current?.fileId === selected ? current : null));
		void loadDetail(selected)
			.then((value) => {
				if (
					ticket === detailSequence.current &&
					requestedVersion === latestDetailVersion.current
				)
					setDetail(value);
			})
			.catch((e) => {
				if (
					ticket === detailSequence.current &&
					requestedVersion === latestDetailVersion.current
				)
					setError(errorText(e));
			});
		return () => {
			detailSequence.current++;
		};
	}, [selected, detailVersion, shouldLoadDetail]);
	function removeReadingItems(
		fileIds: readonly string[],
		nextRevision?: number,
	) {
		setNotice("");
		const current = pageRef.current;
		const removed = new Set(fileIds);
		const removedItems =
			current?.items.filter((i) => removed.has(i.fileId)) ?? [];
		if (current && removedItems.length)
			setPage({
				...current,
				revision: nextRevision ?? current.revision,
				items: current.items.filter((i) => !removed.has(i.fileId)),
				focused:
					current.focused && removed.has(current.focused.fileId)
						? null
						: current.focused,
				total: current.total - removedItems.length,
				unavailable:
					current.unavailable === undefined
						? undefined
						: current.unavailable -
							removedItems.filter((i) => i.fileState !== "available").length,
			});
		if (removed.has(currentSelection.current.id)) {
			const index =
				current?.items.findIndex(
					(i) => i.fileId === currentSelection.current.id,
				) ?? -1;
			const next =
				current?.items.slice(index + 1).find((i) => !removed.has(i.fileId)) ??
				current?.items
					.slice(0, Math.max(0, index))
					.reverse()
					.find((i) => !removed.has(i.fileId));
			detailSequence.current++;
			setSelected(next?.fileId ?? "");
			setDetail(null);
			setDetailOpen(false);
			return next?.fileId ?? "";
		}
	}
	function quickFilesRemoved(
		fileIds: readonly string[],
		outcome: { previousRevision: number; revision: number },
	) {
		const updated =
			!latestLoading.current &&
			latestQueryRevision.current === queryRevision &&
			pageRef.current?.revision === outcome.previousRevision;
		requests.current.invalidate();
		if (!updated) setLoading(true);
		const nextFileId = removeReadingItems(
			fileIds,
			updated ? outcome.revision : undefined,
		);
		onReviewSaved();
		return { nextFileId, updated };
	}
	function catalogIndex(fileId: string) {
		const previous = selectedPosition.current;
		if (
			previous?.fileId === fileId &&
			previous.revision === pageRef.current?.revision
		)
			return previous.index;
		for (const [index, row] of catalogRowsRef.current) {
			if (row.fileId === fileId) return index;
		}
	}
	function removeCatalogItem(fileId: string, nextRevision?: number) {
		const current = pageRef.current;
		const rows = catalogRowsRef.current;
		const index = catalogIndex(fileId);
		if (!current || index === undefined) {
			cancelWindows();
			setCatalogRefresh((value) => value + 1);
			return { nextFileId: undefined };
		}
		cancelWindows();
		const shifted = new Map<number, BrowseItem>();
		for (const [at, row] of rows) {
			if (at !== index) shifted.set(at > index ? at - 1 : at, row);
		}
		setCatalogRows(shifted);
		setPage({
			...current,
			total: current.total - 1,
			revision: nextRevision ?? current.revision,
		});
		if (currentSelection.current.id !== fileId)
			return { nextFileId: undefined };
		const nextIndex = Math.min(index, current.total - 2);
		const nextFileId = shifted.get(nextIndex)?.fileId ?? "";
		selectedPosition.current = nextFileId
			? {
					fileId: nextFileId,
					index: nextIndex,
					revision: nextRevision ?? current.revision,
				}
			: null;
		detailSequence.current++;
		setSelected(nextFileId);
		setDetail(null);
		setDetailOpen(false);
		setNotice("");
		return { nextFileId, nextIndex };
	}
	function hideItem(fileId: string) {
		if (!reading || loading || hiddenFileIds.includes(fileId))
			return { nextFileId: undefined };
		// Staged review needs the full snapshot to validate its scope at session start.
		const nextFileId = includeHiddenInReadingQueue
			? undefined
			: removeReadingItems([fileId]);
		setHiddenFileIds((ids) => [...ids, fileId]);
		return { nextFileId };
	}

	function reloadReading({ resetView = false, revealHidden = true } = {}) {
		if (resetView) {
			invalidate();
			setDetailOpen(false);
			setHiddenFileIds([]);
			setSeriesReviewFileIds(null);
		} else {
			requests.current.invalidate();
			cancelWindows();
			setLoading(true);
		}
		setReadingReload((request) => ({ id: request.id + 1, revealHidden }));
	}
	function reviewSeries(ids: string[] | null) {
		if (ids === null && seriesReviewFileIds === null) return;
		requests.current.invalidate();
		setLoading(true);
		setSeriesReviewFileIds(ids);
	}
	function archiveDeleted(
		fileId: string,
		receipt: { previousRevision: number; revision: number },
	) {
		const current = pageRef.current;
		const visible = reading
			? current?.items.some((item) => item.fileId === fileId)
			: catalogIndex(fileId) !== undefined;
		const updated =
			!latestLoading.current &&
			(reading || catalogOrder !== "personalized") &&
			latestQueryRevision.current === queryRevision &&
			current?.revision === receipt.previousRevision &&
			(receipt.revision === receipt.previousRevision + 1 ||
				(!reading && receipt.revision === receipt.previousRevision + 2)) &&
			Boolean(visible);
		requests.current.invalidate();
		if (!updated) setLoading(true);
		const nextRevision = updated ? receipt.revision : undefined;
		const next = reading
			? {
					nextFileId: removeReadingItems([fileId], nextRevision),
					nextIndex: undefined,
				}
			: removeCatalogItem(fileId, nextRevision);
		onReviewSaved();
		return { ...next, updated };
	}

	async function open(id: string) {
		setOpening(true);
		setError("");
		setNotice("");
		try {
			await openFile(id);
			if (!reading) setNotice("반디뷰에 열기를 요청했습니다.");
		} catch (e) {
			setError(errorText(e));
		} finally {
			setOpening(false);
		}
	}
	const tabStop =
		page?.items.find((item) => item.fileId === selected)?.fileId ??
		page?.items[0]?.fileId;
	const detailRecommendation =
		(reading ? page?.items : [...catalogRows.values()])?.find(
			(i) => i.fileId === detail?.fileId,
		)?.recommendation ??
		(page?.focused?.fileId === detail?.fileId
			? page?.focused?.recommendation
			: undefined) ??
		(page?.anchoredRecommendation?.fileId === detail?.fileId
			? page?.anchoredRecommendation?.value
			: undefined);
	return {
		revision,
		onReviewed,
		group,
		onClearGroup,
		text,
		setText,
		reading,
		favoritesOnly,
		setFavoritesOnly,
		readingOrder,
		hiddenFileIds,
		hideItem,
		reloadReading,
		reviewSeries,
		setReadingOrder,
		showThumbnails,
		setShowThumbnails,
		catalogGrid,
		setCatalogGrid,
		collection,
		setCollection,
		catalogOrder,
		setCatalogOrder,
		catalogRows,
		catalogIndex,
		catalogRestore,
		catalogPosition: position,
		rememberCatalogPosition,
		loadCatalogRange,
		windowLoading,
		windowError,
		setComposing,
		composition,
		page,
		loading,
		folderProgress,
		error,
		notice,
		detail,
		selected,
		detailOpen,
		setDetailOpen,
		opening,
		tabStop,
		detailRecommendation,
		invalidate,
		select,
		archiveDeleted,
		quickFilesRemoved,
		open,
	};
}
