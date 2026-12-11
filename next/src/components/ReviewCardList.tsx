import { Badge } from "@astryxdesign/core/Badge";
import { Button } from "@astryxdesign/core/Button";
import { Card } from "@astryxdesign/core/Card";
import {
	type ButtonHTMLAttributes,
	type Ref,
	useCallback,
	useMemo,
	useRef,
	useState,
} from "react";
import type { BookCardItem } from "../lib/catalog-browse";
import {
	type CatalogItem,
	collectionLabels,
	stateLabels,
} from "../lib/library";
import { type QuickKind, quickButtonLabels } from "../lib/quick-curation";
import { reasonText } from "../lib/reading";
import { ThumbnailQueue } from "../lib/thumbnail-queue";
import BookThumbnail from "./BookThumbnail";
import ReviewProgress from "./ReviewProgress";

function ignoreThumbnailCompletion() {}

export default function ReviewCardList({
	items,
	showThumbnails,
	revision,
	rowProps,
	gridActions,
	quickAction,
	loading,
	listRef,
	virtual,
}: {
	items: BookCardItem[];
	showThumbnails: boolean;
	revision: number | undefined;
	loading: boolean;
	listRef: Ref<HTMLUListElement>;
	virtual?: {
		rows: ReadonlyMap<number, BookCardItem>;
		start: number;
		end: number;
		total: number;
		rowHeight: number;
		stride: number;
		columns: number;
		columnWidth: number | null;
		gap: number;
		onScroll: () => void;
	};
	rowProps: (
		item: CatalogItem,
		index: number,
	) => ButtonHTMLAttributes<HTMLButtonElement>;
	gridActions?: {
		busy: boolean;
		onOpen: (item: CatalogItem, index: number) => void;
		onDetails: (item: CatalogItem, index: number) => void;
	};
	quickAction?: {
		kinds: (fileId: string) => QuickKind[];
		onArtistRetention: (item: CatalogItem, index: number) => void;
		onOpen: (
			item: CatalogItem,
			index: number,
			kind: QuickKind,
			opener: HTMLButtonElement,
		) => void;
		disabled: boolean;
	};
}) {
	const grid = typeof virtual?.columnWidth === "number";
	const rows: { item: BookCardItem; index: number }[] = [];
	if (virtual) {
		for (let index = virtual.start; index < virtual.end; index++) {
			const item = virtual.rows.get(index);
			if (item) rows.push({ item, index });
		}
	} else {
		for (const [index, item] of items.entries()) rows.push({ item, index });
	}
	const queue = useMemo(() => new ThumbnailQueue(), []);
	const scope = useMemo(
		() => ({ revision, showThumbnails }),
		[revision, showThumbnails],
	);
	const latestScope = useRef(scope);
	latestScope.current = scope;
	const covers = useMemo(
		() =>
			new Set(
				items
					.filter(
						(item) =>
							item.fileState === "available" &&
							["zip", "cbz"].includes(item.format.toLowerCase()),
					)
					.map((item) => item.fileId),
			),
		[items],
	);
	const [batch, setBatch] = useState<{
		scope: typeof scope;
		finished: Set<string>;
	} | null>(null);
	const finishThumbnail = useCallback(
		(fileId: string) => {
			if (latestScope.current !== scope) return;
			setBatch((previous) => {
				const finished = previous?.scope === scope ? previous.finished : null;
				if (finished?.has(fileId)) return previous;
				return { scope, finished: new Set(finished).add(fileId) };
			});
		},
		[scope],
	);
	const finished = batch?.scope === scope ? batch.finished : null;
	let completed = 0;
	if (finished) {
		for (const id of finished) if (covers.has(id)) completed++;
	}
	const removedLoadedCovers = finished !== null && finished.size > completed;
	const progress = useMemo(
		() => ({ completed, total: covers.size }),
		[completed, covers.size],
	);
	return (
		<>
			{!virtual &&
				showThumbnails &&
				(completed < covers.size || !removedLoadedCovers) && (
					<ReviewProgress
						key={revision}
						label="썸네일 로딩"
						progress={progress}
					/>
				)}
			<ul
				ref={listRef}
				className={
					virtual
						? `book-list review-card-list catalog-card-list${grid ? " catalog-card-grid" : ""}`
						: "book-list review-card-list"
				}
				aria-label={
					grid ? "장서 그리드" : virtual ? "장서 목록" : "신작 검토 목록"
				}
				onScroll={virtual?.onScroll}
				aria-busy={loading}
			>
				{virtual && (
					<li
						aria-hidden="true"
						className="catalog-card-spacer"
						style={{
							height: Math.max(
								0,
								Math.ceil(virtual.total / virtual.columns) * virtual.stride -
									virtual.gap,
							),
						}}
					/>
				)}
				{rows.map(({ item, index }) => {
					const format = item.format.toUpperCase();
					const available = item.fileState === "available";
					const titleId = `review-card-title-${item.fileId}`;
					const metaId = `review-card-meta-${item.fileId}`;
					const previewable = available && ["ZIP", "CBZ"].includes(format);
					const reasons = item.recommendation?.reasons.slice(0, 2);
					const selection = rowProps(item, index);
					const kinds = quickAction?.kinds(item.fileId) ?? [];
					const artists = item.preferredArtists ?? [];
					return (
						<li
							key={item.fileId}
							aria-posinset={virtual ? index + 1 : undefined}
							aria-setsize={virtual?.total}
							style={
								virtual
									? {
											top: Math.floor(index / virtual.columns) * virtual.stride,
											height: virtual.rowHeight,
											...(virtual.columnWidth === null
												? {}
												: {
														width: virtual.columnWidth,
														insetInlineStart:
															(index % virtual.columns) *
															(virtual.columnWidth + virtual.gap),
													}),
										}
									: undefined
							}
						>
							<Card className="review-card" padding={0}>
								<button
									{...selection}
									type="button"
									data-index={index}
									aria-labelledby={titleId}
									aria-describedby={metaId}
								>
									{showThumbnails && (
										<BookThumbnail
											key={`${item.fileId}:${revision}:${item.fileState}`}
											queue={queue}
											onFinished={
												virtual ? ignoreThumbnailCompletion : finishThumbnail
											}
											fileId={previewable ? item.fileId : null}
										/>
									)}
									<span className="review-card-copy">
										<span
											className="book-title"
											id={titleId}
											title={item.title}
										>
											{item.title}
										</span>
										<span className="review-card-meta" id={metaId}>
											<span className="card-artists">
												{item.artists.join(", ") || "작가 미상"}
											</span>
											{quickAction && artists.length > 0 && (
												<span className="review-preferred-artist">
													선호 작가 · {artists.join(", ")}
												</span>
											)}
											{(!grid || !available) && (
												<span className="reading-file-meta">
													{virtual && !grid && (
														<Badge
															label={
																collectionLabels[item.collection] ??
																item.collection
															}
														/>
													)}
													{!grid && <Badge label={format} />}
													<Badge
														label={
															stateLabels[item.fileState] ?? item.fileState
														}
														variant={available ? "success" : "warning"}
													/>
												</span>
											)}
											{!grid && !!reasons?.length && (
												<span className="reading-reasons">
													{reasons.map((reason) => (
														<span key={`${reason.kind}:${reason.value}`}>
															{reasonText(reason)}
														</span>
													))}
												</span>
											)}
										</span>
									</span>
								</button>
								{quickAction && (kinds.length > 0 || artists.length > 0) && (
									<div className="review-card-actions">
										{kinds.map((kind) => (
											<Button
												key={kind}
												label={quickButtonLabels[kind]}
												aria-label={`${item.title} ${quickButtonLabels[kind]}`}
												size="sm"
												variant="secondary"
												aria-haspopup="dialog"
												tabIndex={selection.tabIndex}
												isDisabled={quickAction.disabled}
												onClick={(event) =>
													quickAction.onOpen(
														item,
														index,
														kind,
														event.currentTarget,
													)
												}
											/>
										))}
										{artists.length > 0 && (
											<Button
												label="작가 보관"
												aria-label={`${item.title} 작가 보관`}
												size="sm"
												variant="primary"
												aria-haspopup="dialog"
												tabIndex={selection.tabIndex}
												isDisabled={quickAction.disabled}
												onClick={() =>
													quickAction.onArtistRetention(item, index)
												}
											/>
										)}
									</div>
								)}
								{gridActions && (
									<div className="catalog-grid-actions">
										<Button
											label="보기"
											aria-label={`${item.title} 보기`}
											size="sm"
											variant={
												selection["aria-pressed"] ? "primary" : "secondary"
											}
											width="100%"
											tabIndex={selection.tabIndex}
											isDisabled={!available || gridActions.busy}
											onClick={() => gridActions.onOpen(item, index)}
										/>
										<Button
											label="상세"
											aria-label={`${item.title} 상세`}
											aria-haspopup="dialog"
											size="sm"
											variant="ghost"
											width="100%"
											tabIndex={selection.tabIndex}
											onClick={() => gridActions.onDetails(item, index)}
										/>
									</div>
								)}
							</Card>
						</li>
					);
				})}
			</ul>
		</>
	);
}
