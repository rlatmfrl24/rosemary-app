import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { Dialog } from "@astryxdesign/core/Dialog";
import { Icon } from "@astryxdesign/core/Icon";
import {
	SegmentedControl,
	SegmentedControlItem,
} from "@astryxdesign/core/SegmentedControl";
import { Selector } from "@astryxdesign/core/Selector";
import { Switch } from "@astryxdesign/core/Switch";
import { TextInput } from "@astryxdesign/core/TextInput";
import {
	type ButtonHTMLAttributes,
	type InputHTMLAttributes,
	useCallback,
	useEffect,
	useLayoutEffect,
	useMemo,
	useRef,
	useState,
} from "react";
import type { useLibrary } from "../app/useLibrary";
import type { useRetention } from "../app/useRetention";
import type { CatalogOrder } from "../lib/catalog-browse";
import { LatestRequest } from "../lib/latest-request";
import { type CatalogItem, collectionLabels, errorText } from "../lib/library";
import type {
	QuickCandidate,
	QuickKind,
	QuickResult,
} from "../lib/quick-curation";
import {
	canDeleteNewArchive,
	deleteNewArchive,
	prepareNewArchiveDeletion,
} from "../lib/review";
import {
	applyStoredArchive,
	canManageStoredArchive,
	prepareStoredArchive,
	type StoredArchiveAction,
	type StoredConfirmation,
} from "../lib/stored-trash";
import ArchiveDeleteDialog from "./ArchiveDeleteDialog";
import BookDetail, { type ReviewTagTools } from "./BookDetail";
import QuickCurationDialog, {
	type QuickSelection,
} from "./QuickCurationDialog";
import ReviewCardList from "./ReviewCardList";
import ReviewProgress, { ReviewLoading } from "./ReviewProgress";
import ReviewRetention from "./ReviewRetention";
import { useCatalogViewport } from "./useCatalogViewport";

const readingOrders = [
	{ value: "personalized", label: "추천순" },
	{ value: "registered", label: "등록순" },
];
const collectionOptions = Object.entries(collectionLabels)
	.filter(([value]) => value !== "new")
	.map(([value, label]) => ({ value, label }));
const searchInputAttributes = { maxLength: 512 } satisfies Pick<
	InputHTMLAttributes<HTMLInputElement>,
	"maxLength"
>;

export default function LibraryBrowser({
	model,
	tagTools,
	onArchiveDeleted,
	onQuickApplied,
	retentionTools,
}: {
	model: ReturnType<typeof useLibrary>;
	tagTools?: ReviewTagTools;
	onArchiveDeleted?: (revision: number, queueUpdated: boolean) => void;
	onQuickApplied?: (result: QuickResult) => void;
	retentionTools?: {
		model: ReturnType<typeof useRetention>;
		onSettings: () => void;
	};
}) {
	const {
		group,
		onClearGroup,
		text,
		setText,
		reading,
		readingOrder,
		setReadingOrder,
		showThumbnails,
		setShowThumbnails,
		collection,
		setCollection,
		catalogOrder,
		setCatalogOrder,
		catalogRows,
		catalogRestore,
		catalogPosition,
		loadCatalogRange,
		windowError,
		windowLoading,
		setComposing,
		composition,
		page,
		loading,
		folderProgress,
		error,
		notice,
		selected,
		opening,
		tabStop,
		invalidate,
		select,
		open,
	} = model;
	const [narrow, setNarrow] = useState(
		() => matchMedia("(max-width:1023px)").matches,
	);
	const grid = !reading && model.catalogGrid;
	const usesDetailDialog = narrow || grid;
	const showDetailDialog =
		usesDetailDialog && Boolean(selected) && model.detailOpen;
	const [deletion, setDeletion] = useState<{
		title: string;
		action: StoredArchiveAction;
		confirmation: StoredConfirmation | null;
	} | null>(null);
	const [reviewBusy, setReviewBusy] = useState(false);
	const [reviewError, setReviewError] = useState("");
	const [quick, setQuick] = useState<QuickSelection | null>(null);
	const quickOpener = useRef<HTMLButtonElement | null>(null);
	const candidatesByFile = useMemo(() => {
		const entries = new Map<string, QuickCandidate[]>();
		for (const candidate of page?.quickOptions ?? []) {
			for (const book of candidate.books) {
				const items = entries.get(book.fileId);
				if (items) items.push(candidate);
				else entries.set(book.fileId, [candidate]);
			}
		}
		return entries;
	}, [page?.quickOptions]);
	const seriesFiles = useMemo(
		() =>
			new Set(
				page?.reviewCases
					?.filter((row) => row.candidate.kind === "series")
					.flatMap((row) => row.fileIds),
			),
		[page?.reviewCases],
	);
	const reviewWork = useRef(false);
	const deletionPreparation = useRef(new LatestRequest());
	useEffect(() => {
		const preparation = deletionPreparation.current;
		return () => preparation.invalidate();
	}, []);
	const deleteOpener = useRef<HTMLElement | null>(null);
	const reviewList = useRef<HTMLUListElement>(null);
	const reviewCount = useRef<HTMLHeadingElement>(null);
	const continueReview = useRef<{
		fileId: string;
		scrollTop: number;
		fixed: boolean;
	} | null>(null);
	const [focusRequest, setFocusRequest] = useState<{
		index: number;
		restore: typeof catalogRestore;
		fileId?: string;
	} | null>(null);
	let focusIndex: number | null = null;
	if (focusRequest?.restore === catalogRestore) {
		focusIndex = Math.min(focusRequest.index, (page?.total ?? 0) - 1);
	} else if (focusRequest?.fileId !== undefined) {
		focusIndex =
			model.catalogIndex(focusRequest.fileId) ??
			Math.min(focusRequest.index, (page?.total ?? 0) - 1);
	}
	const viewport = useCatalogViewport(
		reviewList,
		!reading,
		page?.total ?? 0,
		{ thumbnails: showThumbnails, grid },
		catalogRestore,
		catalogPosition,
		model.rememberCatalogPosition,
	);
	useEffect(() => {
		if (reading) return;
		if (
			focusIndex !== null &&
			focusIndex >= 0 &&
			!catalogRows.has(focusIndex)
		) {
			loadCatalogRange(focusIndex, focusIndex + 1);
		} else {
			loadCatalogRange(viewport.start, viewport.end + 5);
		}
	}, [
		reading,
		focusIndex,
		catalogRows,
		viewport.start,
		viewport.end,
		loadCatalogRange,
	]);
	useEffect(() => {
		if (
			reading ||
			focusIndex === null ||
			deletion ||
			showDetailDialog ||
			loading
		)
			return;
		if (focusIndex < 0) {
			reviewCount.current?.focus({ preventScroll: true });
			setFocusRequest(null);
			return;
		}
		const item = catalogRows.get(focusIndex);
		if (focusIndex < viewport.start || focusIndex >= viewport.end) {
			if (focusRequest?.fileId !== undefined) viewport.reveal(focusIndex);
			return;
		}
		if (!item) return;
		const list = reviewList.current;
		const row = list?.querySelector<HTMLButtonElement>(
			`button[data-index="${focusIndex}"]`,
		);
		if (!row) return;
		select(item, false, focusIndex);
		row.focus({ preventScroll: true });
		setFocusRequest(null);
	}, [
		reading,
		focusIndex,
		focusRequest,
		catalogRows,
		viewport.start,
		viewport.end,
		deletion,
		showDetailDialog,
		loading,
		select,
		viewport.reveal,
	]);
	function focusCatalogAt(index: number, fileId?: string) {
		viewport.reveal(index);
		setFocusRequest({ index, restore: catalogRestore, fileId });
	}
	function continueAfterRemoval(
		next: { nextFileId?: string; nextIndex?: number },
		scrollTop: number,
		fixed = false,
	) {
		if (next.nextIndex !== undefined)
			focusCatalogAt(next.nextIndex, next.nextFileId);
		else if (next.nextFileId !== undefined)
			continueReview.current = { fileId: next.nextFileId, scrollTop, fixed };
	}
	useEffect(() => {
		const m = matchMedia("(max-width:1023px)");
		const update = () => setNarrow(m.matches);
		m.addEventListener("change", update);
		return () => m.removeEventListener("change", update);
	}, []);
	const restoreReviewFocus = useCallback(
		(beforePaint: boolean) => {
			if (deletion || showDetailDialog || quick) return;
			const continuation = continueReview.current;
			if (!continuation) return;
			// The native detail dialog returns focus during its passive close effect.
			if (
				beforePaint &&
				(!continuation.fixed || document.querySelector(".book-dialog[open]"))
			)
				return;
			continueReview.current = null;
			const list = reviewList.current;
			if (list) {
				if (continuation.fileId === selected)
					list.scrollTop = continuation.scrollTop;
				if (continuation.fixed) list.style.removeProperty("overflow-anchor");
			}
			if (continuation.fileId !== selected) return;
			if (!selected) {
				reviewCount.current?.focus({ preventScroll: true });
				return;
			}
			if (!list) return;
			const row = Array.from(
				list.querySelectorAll<HTMLButtonElement>(".book-row"),
			).find((item) => item.value === selected);
			if (row && !continuation.fixed) {
				const bounds = row.getBoundingClientRect();
				const viewport = list.getBoundingClientRect();
				if (bounds.bottom <= viewport.top) {
					list.scrollTop += bounds.top - viewport.top;
				} else if (bounds.top >= viewport.bottom) {
					list.scrollTop += bounds.bottom - viewport.bottom;
				}
			}
			(row ?? reviewCount.current)?.focus({ preventScroll: true });
		},
		[deletion, selected, showDetailDialog, quick],
	);
	useLayoutEffect(() => restoreReviewFocus(true), [restoreReviewFocus]);
	useEffect(() => restoreReviewFocus(false), [restoreReviewFocus]);
	function restoreRowFocus() {
		const row = Array.from(
			reviewList.current?.querySelectorAll<HTMLButtonElement>(".book-row") ??
				[],
		).find((row) => row.value === selected);
		if (row) row.focus({ preventScroll: grid });
		else if (!reading) {
			const index = model.catalogIndex(selected);
			if (index !== undefined) focusCatalogAt(index);
			else reviewCount.current?.focus();
		}
	}

	function closeDetail() {
		model.setDetailOpen(false);
		requestAnimationFrame(restoreRowFocus);
	}

	function openQuick(
		candidates: QuickCandidate[],
		anchor: string,
		opener: HTMLButtonElement,
	) {
		if (!candidates.length) return;
		quickOpener.current = opener;
		setQuick({ candidates, anchor });
	}

	function closeQuick(reclassified = false) {
		if (reclassified) model.onReviewed();
		setQuick(null);
		const opener = quickOpener.current;
		requestAnimationFrame(() => {
			const currentRow = reviewList.current?.querySelector<HTMLButtonElement>(
				".book-row[aria-pressed=true]",
			);
			if (currentRow && currentRow.value !== selected) return;
			if (opener?.isConnected) opener.focus({ preventScroll: true });
			else {
				const focused = document.activeElement;
				if (
					focused &&
					focused !== document.body &&
					focused !== document.documentElement
				)
					return;
				if (showDetailDialog)
					document
						.querySelector<HTMLButtonElement>(".book-dialog .detail-close")
						?.focus();
				else restoreRowFocus();
			}
		});
	}

	function quickApplied(result: QuickResult) {
		if (!result.removedFromReview.length) {
			onQuickApplied?.(result);
			return;
		}
		const scrollTop = reviewList.current?.scrollTop ?? 0;
		const removed = model.quickFilesRemoved(result.removedFromReview, result);
		continueAfterRemoval(removed, scrollTop);
		if (removed.nextFileId !== undefined && result.state === "done")
			setQuick(null);
		onQuickApplied?.(result);
	}
	const quickTools = reading
		? { candidates: candidatesByFile.get(selected) ?? [], onOpen: openQuick }
		: undefined;

	function searchChanged(value: string) {
		invalidate(!composition.current);
		setText(value);
	}

	function compositionStarted() {
		composition.current = true;
		invalidate(false);
		setComposing(true);
	}

	function compositionEnded(value: string) {
		composition.current = false;
		invalidate();
		setText(value);
		setComposing(false);
	}
	async function runReviewAction(action: () => Promise<void>) {
		if (reviewWork.current) return;
		reviewWork.current = true;
		setReviewBusy(true);
		setReviewError("");
		try {
			await action();
		} catch (e) {
			setReviewError(errorText(e));
		} finally {
			reviewWork.current = false;
			setReviewBusy(false);
		}
	}
	function hide(fileId: string) {
		if (
			deletion ||
			loading ||
			opening ||
			reviewWork.current ||
			retentionTools?.model.busy
		)
			return;
		const list = reviewList.current;
		const scrollTop = list?.scrollTop ?? 0;
		const next = model.hideItem(fileId);
		if (list && next.nextFileId !== undefined)
			list.style.overflowAnchor = "none";
		continueAfterRemoval(next, scrollTop, true);
	}
	function requestDeletion(
		{ fileId, title }: Pick<CatalogItem, "fileId" | "title">,
		action: StoredArchiveAction = "purge",
	) {
		if (
			deletion ||
			loading ||
			opening ||
			reviewWork.current ||
			retentionTools?.model.busy
		)
			return;
		deleteOpener.current =
			document.activeElement instanceof HTMLElement
				? document.activeElement
				: null;
		if (reading) {
			setReviewError("");
			setDeletion({ title, action: "purge", confirmation: null });
			void deletionPreparation.current.run(
				() => prepareNewArchiveDeletion(fileId),
				(prepared) =>
					setDeletion({
						title: prepared.title,
						action: "purge",
						confirmation: { ...prepared, action: "purge" },
					}),
				(error) => setReviewError(errorText(error)),
			);
			return;
		}
		void runReviewAction(async () => {
			const confirmation = await prepareStoredArchive(fileId, action);
			setDeletion({ title: confirmation.title, action, confirmation });
		});
	}
	function cancelDeletion() {
		if (reviewWork.current) return;
		deletionPreparation.current.invalidate();
		setDeletion(null);
		setReviewError("");
		const opener = deleteOpener.current;
		requestAnimationFrame(() => {
			// Keep the focus restored by the dialog or moved by the user.
			const focused = document.activeElement;
			if (
				focused &&
				focused !== document.body &&
				focused !== document.documentElement
			)
				return;
			if (opener?.isConnected) opener.focus();
			else if (!showDetailDialog) restoreRowFocus();
		});
	}
	const reviewActions = {
		busy:
			reviewBusy ||
			loading ||
			opening ||
			Boolean(deletion) ||
			Boolean(retentionTools?.model.busy),
		hide,
		requestDeletion,
	};
	function openGridArchive(item: CatalogItem, index: number) {
		if (reviewActions.busy || item.fileState !== "available") return;
		select(item, false, index);
		void open(item.fileId);
	}
	const catalogTabStop = (() => {
		for (let index = viewport.start; index < viewport.end; index++) {
			if (catalogRows.get(index)?.fileId === selected) return selected;
		}
		return catalogRows.get(viewport.first)?.fileId;
	})();

	function rowProps(
		item: CatalogItem,
		index: number,
	): ButtonHTMLAttributes<HTMLButtonElement> {
		return {
			className: `book-row ${selected === item.fileId ? "selected" : ""}`,
			value: item.fileId,
			"aria-pressed": selected === item.fileId,
			"aria-keyshortcuts": reading
				? canDeleteNewArchive(item)
					? "Delete Shift+Delete"
					: "Delete"
				: canManageStoredArchive(item)
					? "Delete Shift+Delete"
					: undefined,
			tabIndex: (reading ? tabStop : catalogTabStop) === item.fileId ? 0 : -1,
			onFocus: () => select(item, false, index),
			onClick: (e) => {
				if (grid) e.currentTarget.focus({ preventScroll: true });
				select(item, !grid, index);
			},
			onDoubleClick: () => {
				if (grid) openGridArchive(item, index);
				else if (item.fileState === "available") void open(item.fileId);
			},
			onKeyDown: (e) => {
				if (e.key === "Delete" && !e.ctrlKey && !e.altKey && !e.metaKey) {
					e.preventDefault();
					if (e.repeat || e.nativeEvent.isComposing) return;
					if (reading) {
						if (!e.shiftKey) hide(item.fileId);
						else if (canDeleteNewArchive(item)) requestDeletion(item);
					} else if (canManageStoredArchive(item)) {
						requestDeletion(item, e.shiftKey ? "purge" : "trash");
					}
					return;
				}
				if (e.key === "Enter") {
					e.preventDefault();
					if (grid) {
						if (!e.repeat && !e.nativeEvent.isComposing)
							openGridArchive(item, index);
					} else {
						select(item, true, index);
						if (item.fileState === "available" && !opening)
							void open(item.fileId);
					}
					return;
				}
				const horizontal =
					grid && (e.key === "ArrowRight" || e.key === "ArrowLeft");
				if (
					!horizontal &&
					!["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key)
				)
					return;
				e.preventDefault();
				if (!reading) {
					const total = page?.total ?? 0;
					const step = horizontal ? 1 : viewport.columns;
					const forward = e.key === "ArrowDown" || e.key === "ArrowRight";
					const next =
						e.key === "Home"
							? 0
							: e.key === "End"
								? total - 1
								: index + (forward ? step : -step);
					if (total) focusCatalogAt(Math.max(0, Math.min(total - 1, next)));
					return;
				}
				const rows = e.currentTarget
					.closest(".book-list")
					?.querySelectorAll<HTMLButtonElement>(".book-row");
				if (!rows?.length) return;
				const next =
					e.key === "Home"
						? 0
						: e.key === "End"
							? rows.length - 1
							: index + (e.key === "ArrowDown" ? 1 : -1);
				rows[Math.max(0, Math.min(rows.length - 1, next))]?.focus();
			},
		};
	}

	const feedback = (
		<>
			{error && <Banner role="alert" status="error" title={error} />}
			{reviewError && !deletion && (
				<Banner role="alert" status="error" title={reviewError} />
			)}
			{notice && <p role="status">{notice}</p>}
			{!loading && page?.folderWarning && (
				<p role="status">{page.folderWarning}</p>
			)}
		</>
	);
	if (reading && loading && !page) {
		return <ReviewLoading progress={folderProgress} />;
	}
	return (
		<section
			className="library-browser"
			aria-label={reading ? "신작 검토" : "장서 탐색"}
			aria-busy={loading}
			data-total={page?.total ?? 0}
			data-offset={reading ? 0 : viewport.first}
			data-loaded={reading ? (page?.items.length ?? 0) : catalogRows.size}
			data-mode={reading ? "reading" : "all"}
			data-view={reading ? undefined : grid ? "grid" : "list"}
		>
			{!reading && (
				<fieldset className="browse-controls" aria-label="장서 검색과 필터">
					<TextInput
						{...searchInputAttributes}
						containerClassName="search-field"
						label="장서 검색"
						aria-label="장서 검색"
						type="search"
						placeholder="제목, 작가, 태그"
						value={text}
						onCompositionStart={compositionStarted}
						onCompositionEnd={(e) =>
							compositionEnded((e.currentTarget as HTMLInputElement).value)
						}
						onChange={searchChanged}
					/>
					<Selector
						containerClassName="browse-filter"
						id="library-collection-filter"
						label="보관 구분"
						options={collectionOptions}
						value={collection}
						onChange={(value) => {
							invalidate();
							setCollection(value);
						}}
					/>
					{group && (
						<div className="library-group-filter">
							<strong>
								{group.kind === "artist" ? "작가" : "시리즈"} · {group.name}
							</strong>
							<Button
								label="모음 필터 해제"
								size="sm"
								onClick={() => {
									invalidate();
									onClearGroup();
								}}
							/>
						</div>
					)}
				</fieldset>
			)}
			{/* Keep the grid viewport at the same height while its dialog is open. */}
			{(grid || !showDetailDialog) && feedback}
			<div className="library-layout">
				<div className="review-list-column">
					<div className="review-list-toolbar">
						<div>
							<h2 ref={reviewCount} tabIndex={-1}>
								{page ? `${page.total.toLocaleString()}개 작품` : "작품 목록"}
							</h2>
							{loading &&
							(!folderProgress ||
								folderProgress.completed === folderProgress.total) ? (
								<span role="status">불러오는 중…</span>
							) : windowLoading ? (
								<span role="status">목록 이어 불러오는 중…</span>
							) : null}
						</div>
						<fieldset
							className="reading-controls"
							aria-label={reading ? "신작 검토 목록 설정" : "장서 목록 설정"}
						>
							{!grid && (
								<Switch
									label="썸네일"
									value={showThumbnails}
									onChange={setShowThumbnails}
								/>
							)}
							<Selector
								id={reading ? undefined : "catalog-sort"}
								label={reading ? "읽기 순서" : "장서 정렬"}
								isLabelHidden
								size="sm"
								options={
									reading
										? readingOrders
										: [
												{
													value: "title",
													label:
														group?.kind === "series" ? "권·편순" : "제목순",
												},
												{ value: "registered", label: "최근 등록순" },
												{ value: "personalized", label: "추천순" },
											]
								}
								value={reading ? readingOrder : catalogOrder}
								onChange={(value) => {
									if (value === (reading ? readingOrder : catalogOrder)) return;
									invalidate();
									if (reading) setReadingOrder(value);
									else setCatalogOrder(value as CatalogOrder);
								}}
							/>
							{!reading && (
								<SegmentedControl
									label="장서 표시 방식"
									size="sm"
									value={grid ? "grid" : "list"}
									isDisabled={reviewActions.busy}
									onChange={(view) => {
										model.setDetailOpen(false);
										model.setCatalogGrid(view === "grid");
									}}
								>
									<SegmentedControlItem
										value="list"
										label="목록"
										icon={<Icon icon="menu" size="sm" />}
									/>
									<SegmentedControlItem
										value="grid"
										label="그리드"
										icon={<Icon icon="viewColumns" size="sm" />}
									/>
								</SegmentedControl>
							)}
							<Button
								label="다시 불러오기"
								size="sm"
								variant="secondary"
								isDisabled={reviewActions.busy}
								onClick={() => model.reloadReading()}
							/>
							{reading && model.hiddenFileIds.length > 0 && (
								<small className="reading-context" role="status">
									숨김 {model.hiddenFileIds.length.toLocaleString()}개
								</small>
							)}
							{retentionTools && (
								<ReviewRetention
									{...retentionTools}
									fileIds={
										page?.items
											.map((item) => item.fileId)
											.filter((id) => !seriesFiles.has(id)) ?? []
									}
									reservedSeriesCount={
										page?.items.filter((item) => seriesFiles.has(item.fileId))
											.length ?? 0
									}
									revision={page?.revision}
									hiddenFileIds={model.hiddenFileIds}
									disabled={reviewActions.busy}
								/>
							)}
						</fieldset>
					</div>
					{reading && (
						<ReviewProgress label="압축 파일 검사" progress={folderProgress} />
					)}
					{!reading && windowError && (
						<Banner role="alert" title={windowError} status="error">
							<Button
								label="목록 이어 불러오기"
								size="sm"
								variant="secondary"
								onClick={() =>
									loadCatalogRange(
										focusIndex ?? viewport.start,
										focusIndex === null ? viewport.end + 5 : focusIndex + 1,
										true,
									)
								}
							/>
						</Banner>
					)}
					<ReviewCardList
						items={page?.items ?? []}
						showThumbnails={grid || showThumbnails}
						revision={page?.thumbnailRevision}
						rowProps={rowProps}
						quickAction={
							reading
								? {
										kinds: (fileId) => [
											...new Set<QuickKind>(
												candidatesByFile
													.get(fileId)
													?.filter((c) => c.state !== "done")
													.map((c) => c.kind),
											),
										],
										onArtistRetention: (item, index) => {
											select(item, false, index);
											retentionTools?.model.showReviewPlan({
												fileId: item.fileId,
											});
										},
										disabled: reviewActions.busy,
										onOpen: (item, index, kind, opener) => {
											select(item, false, index);
											openQuick(
												candidatesByFile
													.get(item.fileId)
													?.filter(
														(c) => c.kind === kind && c.state !== "done",
													) ?? [],
												item.fileId,
												opener,
											);
										},
									}
								: undefined
						}
						gridActions={
							grid
								? {
										busy: reviewActions.busy,
										onOpen: openGridArchive,
										onDetails: (item, index) => select(item, true, index),
									}
								: undefined
						}
						loading={loading}
						listRef={reviewList}
						virtual={
							reading
								? undefined
								: {
										...viewport,
										rows: catalogRows,
										total: page?.total ?? 0,
									}
						}
					/>

					{!loading && page?.total === 0 && (
						<p className="no-results">
							{reading
								? "검토할 일반 신작이 없습니다."
								: "검색 결과가 없습니다."}
						</p>
					)}
				</div>
				{usesDetailDialog ? (
					<Dialog
						className={
							grid
								? "book-dialog reading-dialog catalog-grid-dialog"
								: "book-dialog reading-dialog"
						}
						isOpen={showDetailDialog}
						aria-label="선택한 작품 상세"
						width={460}
						maxHeight="90dvh"
						purpose="info"
						padding={3}
						onOpenChange={(open) => {
							if (!open) closeDetail();
						}}
					>
						<Button
							label="상세 닫기"
							size="sm"
							variant="secondary"
							className="detail-close"
							onClick={closeDetail}
						/>
						{showDetailDialog && feedback}
						{showDetailDialog && (
							<BookDetail
								model={model}
								showCover={grid}
								reviewActions={reviewActions}
								tagTools={tagTools}
								quickTools={quickTools}
							/>
						)}
					</Dialog>
				) : (
					<BookDetail
						model={model}
						reviewActions={reviewActions}
						tagTools={tagTools}
						quickTools={quickTools}
					/>
				)}
			</div>
			{quick && (
				<QuickCurationDialog
					selection={quick}
					onDismiss={closeQuick}
					onApplied={quickApplied}
				/>
			)}
			{(reading || onArchiveDeleted) && (
				<ArchiveDeleteDialog
					deletion={deletion?.confirmation ?? deletion}
					action={deletion?.action}
					focusAction={reading}
					busy={reviewBusy}
					error={reviewError}
					onCancel={cancelDeletion}
					onConfirm={() => {
						const confirmation = deletion?.confirmation;
						if (!confirmation) return;
						void runReviewAction(async () => {
							const scrollTop = reviewList.current?.scrollTop ?? 0;
							const receipt = reading
								? await deleteNewArchive(confirmation)
								: await applyStoredArchive(confirmation);
							setDeletion(null);
							const result = model.archiveDeleted(confirmation.fileId, receipt);
							continueAfterRemoval(result, scrollTop);
							onArchiveDeleted?.(receipt.revision, result.updated);
						});
					}}
				/>
			)}
		</section>
	);
}
