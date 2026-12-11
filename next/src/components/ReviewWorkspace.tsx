import { Button } from "@astryxdesign/core/Button";
import { Dialog } from "@astryxdesign/core/Dialog";
import { Icon } from "@astryxdesign/core/Icon";
import { Selector } from "@astryxdesign/core/Selector";
import { Switch } from "@astryxdesign/core/Switch";
import {
	type KeyboardEvent,
	useEffect,
	useLayoutEffect,
	useMemo,
	useRef,
	useState,
	useSyncExternalStore,
} from "react";
import type { useLibrary } from "../app/useLibrary";
import type { useRetention } from "../app/useRetention";
import { type CatalogItem, errorText } from "../lib/library";
import { quickFiles } from "../lib/quick-curation";
import { canDeleteNewArchive } from "../lib/review";
import {
	acknowledgeReviewSession,
	activeReviewSession,
	cancelReviewSession,
	loadScreening,
	type ReviewSession,
	setArtistDestination,
	startReviewSession,
} from "../lib/review-session";
import { ThumbnailQueue } from "../lib/thumbnail-queue";
import BookDetail, { type ReviewTagTools } from "./BookDetail";
import QuickCurationDialog, {
	type QuickSelection,
} from "./QuickCurationDialog";
import ReviewProgress from "./ReviewProgress";
import ReviewRetention from "./ReviewRetention";
import ReviewSessionWorkspace from "./ReviewSessionWorkspace";
import ReviewStageFooter from "./ReviewStageFooter";
import ReviewSteps from "./ReviewSteps";
import ScreeningCard from "./ScreeningCard";
import ScreeningDeleteDialog from "./ScreeningDeleteDialog";
import { useScreeningPosition } from "./useScreeningPosition";
import "./review-screening.css";

const titleOrder = new Intl.Collator("ko", {
	numeric: true,
	sensitivity: "base",
});
const sortOptions = [
	{ value: "personalized", label: "추천순" },
	{ value: "registered", label: "등록순" },
	{ value: "title", label: "제목순" },
];

const workSelector = ".screening-work";

const compactWindow = window.matchMedia("(max-width: 1023px)");
const isCompact = () => compactWindow.matches;
function subscribeSize(change: () => void) {
	compactWindow.addEventListener("change", change);
	return () => compactWindow.removeEventListener("change", change);
}

function workButton(list: HTMLUListElement | null, fileId: string) {
	return list?.querySelector<HTMLButtonElement>(
		`${workSelector}[value="${CSS.escape(fileId)}"]`,
	);
}

function scrollRegion(list: HTMLUListElement | null) {
	const region = list?.parentElement;
	if (region && getComputedStyle(region).overflowY === "visible")
		return region.closest<HTMLElement>(".workspace-content");
	return region;
}

function cardOffset(
	work: HTMLButtonElement | null | undefined,
	region: HTMLElement | null | undefined,
) {
	const card = work?.closest(".screening-card");
	if (card && region)
		return (
			card.getBoundingClientRect().top - region.getBoundingClientRect().top
		);
}

interface ListContinuation {
	fileId: string | undefined;
	offset?: number;
	focus: boolean;
}

export default function ReviewWorkspace({
	model,
	onExecuted,
	onArchiveDeleted,
	retention,
	onSettings,
	tagTools,
}: {
	model: ReturnType<typeof useLibrary>;
	onExecuted: () => void;
	onArchiveDeleted: (revision: number, updated: boolean) => void;
	retention: ReturnType<typeof useRetention>;
	onSettings: () => void;
	tagTools: ReviewTagTools;
}) {
	const [artistTargets, setArtistTargets] = useState<string[]>([]);
	const [session, setSession] = useState<ReviewSession | null>(null);
	const [deleting, setDeleting] = useState<{
		item: CatalogItem;
		keyboard: boolean;
	} | null>(null);
	const deleteOpener = useRef<HTMLElement | null>(null);
	const reloadButton = useRef<HTMLButtonElement>(null);
	const screeningHeading = useRef<HTMLHeadingElement>(null);
	const focusScreening = useRef(false);
	const continuation = useRef<ListContinuation | null>(null);
	const [parked, setParked] = useState<ReviewSession | null>(null);
	const [quick, setQuick] = useState<QuickSelection | null>(null);
	const quickOpener = useRef<HTMLButtonElement | null>(null);
	const metadataRequest = useRef(0);
	async function findMetadata(fileId: string, opener: HTMLButtonElement) {
		const request = ++metadataRequest.current;
		try {
			const candidates = (await quickFiles([fileId])).filter(
				(c) => c.kind === "metadata" && c.state !== "done",
			);
			if (request !== metadataRequest.current || !opener.isConnected)
				return true;
			if (!candidates.length) return false;
			quickOpener.current = opener;
			setQuick({ anchor: fileId, candidates });
		} catch (error) {
			if (request === metadataRequest.current && opener.isConnected)
				setIssue(errorText(error));
		}
		return true;
	}
	const compact = useSyncExternalStore(subscribeSize, isCompact);
	const [showDetails, setShowDetails] = useState(false);
	const [inspectorFocus, setInspectorFocus] = useState<"panel" | "tags" | null>(
		null,
	);
	const inspector = useRef<HTMLElement>(null);
	const detailFileId = useRef("");
	const [ready, setReady] = useState(false);
	const [busy, setBusy] = useState(false);
	const [issue, setIssue] = useState("");
	const [attempt, setAttempt] = useState(0);
	const [covers] = useState(() => new ThumbnailQueue());
	const writing = useRef(false);
	const list = useRef<HTMLUListElement>(null);
	const [alphabetical, setAlphabetical] = useState(false);
	const [doubleClickTimeMs, setDoubleClickTimeMs] = useState(500);
	const position = useScreeningPosition(
		list,
		ready && !model.loading && !session,
		setIssue,
	);
	const { restore } = position;
	const { setReadingOrder } = model;
	useEffect(() => {
		let current = true;
		setReady(false);
		if (attempt > 0) setIssue("");
		void Promise.all([activeReviewSession(), loadScreening()]).then(
			([active, draft]) => {
				if (!current) return;
				setSession(null);
				setParked(active);
				setArtistTargets(draft.artistFileIds);
				setDoubleClickTimeMs(draft.doubleClickTimeMs);
				setAlphabetical(draft.sortOrder === "title");
				if (draft.sortOrder !== "title") setReadingOrder(draft.sortOrder);
				restore(draft);
				setReady(true);
			},
			(error) => {
				if (current) setIssue(errorText(error));
			},
		);
		return () => {
			current = false;
		};
	}, [attempt, restore, setReadingOrder]);

	const items = useMemo(() => {
		const books = model.page?.items ?? [];
		return alphabetical
			? [...books].sort(
					(a, b) =>
						titleOrder.compare(a.title, b.title) ||
						a.fileId.localeCompare(b.fileId),
				)
			: books;
	}, [model.page, alphabetical]);
	const hiddenIds = useMemo(
		() => new Set(model.hiddenFileIds),
		[model.hiddenFileIds],
	);
	const visibleItems = useMemo(
		() => items.filter((item) => !hiddenIds.has(item.fileId)),
		[items, hiddenIds],
	);
	const hiddenCount = items.length - visibleItems.length;
	const selected =
		visibleItems.find((item) => item.fileId === model.selected) ??
		visibleItems[0];
	const locked = busy || model.loading || Boolean(deleting);
	const artistIds = useMemo(() => new Set(artistTargets), [artistTargets]);
	const scopeChanged = useMemo(() => {
		if (parked?.status !== "draft") return false;
		const visible = new Set(visibleItems.map((item) => item.fileId));
		const planned = new Set(parked.artistFileIds);
		return (
			visible.size !== parked.scope.length ||
			parked.scope.some((book) => !visible.has(book.fileId)) ||
			visibleItems.some(
				(item) => artistIds.has(item.fileId) !== planned.has(item.fileId),
			)
		);
	}, [parked, visibleItems, artistIds]);
	const canChangeScope = !locked && (!parked || parked.status === "draft");
	const canStart =
		canChangeScope &&
		visibleItems.length > 0 &&
		!model.error &&
		!model.page?.folderWarning;

	useLayoutEffect(() => {
		if (!session && focusScreening.current) {
			focusScreening.current = false;
			screeningHeading.current?.focus({ preventScroll: true });
		}
	}, [session]);

	const { select } = model;
	useLayoutEffect(() => {
		if (selected && selected.fileId !== model.selected) select(selected, false);
	}, [selected, model.selected, select]);
	useEffect(() => {
		if (!compact) setShowDetails(false);
	}, [compact]);
	useEffect(() => {
		if (
			!inspectorFocus ||
			model.detail?.fileId !== selected?.fileId ||
			!inspector.current
		)
			return;
		const frame = requestAnimationFrame(() => {
			const target =
				inspectorFocus === "tags"
					? inspector.current?.querySelector<HTMLElement>(".review-tag-trigger")
					: null;
			(target ?? inspector.current)?.focus();
			setInspectorFocus(null);
		});
		return () => cancelAnimationFrame(frame);
	}, [inspectorFocus, model.detail, selected]);

	useLayoutEffect(() => {
		const pending = continuation.current;
		if (!pending || model.loading || deleting || !list.current) return;
		continuation.current = null;
		const index = visibleItems.findIndex(
			(item) => item.fileId === pending.fileId,
		);
		const next =
			list.current.children[index]?.querySelector<HTMLButtonElement>(
				workSelector,
			);
		const region = scrollRegion(list.current);
		const offset = cardOffset(next, region);
		if (region && offset !== undefined && pending.offset !== undefined)
			region.scrollTop += offset - pending.offset;
		if (pending.focus)
			(next ?? reloadButton.current)?.focus({ preventScroll: true });
	}, [model.loading, deleting, visibleItems]);

	function continueAfterRemoval(id: string) {
		const index = visibleItems.findIndex((item) => item.fileId === id);
		continuation.current = {
			fileId:
				visibleItems[index + 1]?.fileId ?? visibleItems[index - 1]?.fileId,
			offset: cardOffset(
				workButton(list.current, id),
				scrollRegion(list.current),
			),
			focus: true,
		};
	}
	function reload() {
		if (locked || writing.current) return;
		if (selected) {
			if (selected.fileId !== model.selected) model.select(selected, false);
			continuation.current = {
				fileId: selected.fileId,
				offset: cardOffset(
					workButton(list.current, selected.fileId),
					scrollRegion(list.current),
				),
				focus: false,
			};
		}
		setIssue("");
		model.reloadReading();
	}
	function openDetails(item: CatalogItem, tags = false) {
		detailFileId.current = item.fileId;
		model.select(item, false);
		setShowDetails(compact);
		setInspectorFocus(tags ? "tags" : compact ? null : "panel");
	}
	function closeDetails() {
		setInspectorFocus(null);
		setShowDetails(false);
		const fileId = detailFileId.current;
		requestAnimationFrame(() =>
			(workButton(list.current, fileId) ?? reloadButton.current)?.focus({
				preventScroll: true,
			}),
		);
	}
	function hide(id: string) {
		if (locked || writing.current) return;
		continueAfterRemoval(id);
		setShowDetails(false);
		setInspectorFocus(null);
		model.hideItem(id);
	}
	function requestDelete(
		item: CatalogItem,
		opener: HTMLElement | null,
		keyboard = false,
	) {
		if (locked || writing.current || !canDeleteNewArchive(item)) return;
		deleteOpener.current = opener;
		setDeleting({ item, keyboard });
	}
	function deletionShortcut(event: KeyboardEvent<HTMLElement>) {
		const target = event.target;
		if (
			event.defaultPrevented ||
			event.key !== "Delete" ||
			event.ctrlKey ||
			event.metaKey ||
			event.altKey ||
			!(target instanceof HTMLElement) ||
			!event.currentTarget.contains(target) ||
			target.closest(
				"input,textarea,select,[contenteditable]:not([contenteditable=false]),[role=menu],[role=listbox]",
			)
		)
			return;
		const dialog = target.closest("dialog");
		if (dialog && !dialog.matches(".screening-detail-dialog")) return;
		const card = target.closest(".screening-card");
		if (
			!card &&
			!target.closest("#screening-inspector, .screening-detail-dialog")
		)
			return;
		const id =
			card?.querySelector<HTMLButtonElement>(workSelector)?.value ??
			selected?.fileId;
		const item = visibleItems.find((book) => book.fileId === id);
		if (!item) return;
		event.preventDefault();
		if (
			locked ||
			writing.current ||
			event.repeat ||
			event.nativeEvent.isComposing
		)
			return;
		if (event.shiftKey) requestDelete(item, target, true);
		else hide(item.fileId);
	}
	async function resumeParked() {
		if (locked || writing.current) return;
		writing.current = true;
		setBusy(true);
		try {
			const current = await activeReviewSession();
			setParked(current);
			setSession(current);
			setIssue("");
		} catch (error) {
			setIssue(errorText(error));
		} finally {
			writing.current = false;
			setBusy(false);
		}
	}
	async function changeArtist(id: string) {
		if (locked || writing.current) return;
		writing.current = true;
		setBusy(true);
		try {
			setArtistTargets(await setArtistDestination(id, !artistIds.has(id)));
			setIssue("");
		} catch (error) {
			setIssue(errorText(error));
		} finally {
			writing.current = false;
			setBusy(false);
		}
	}
	async function start() {
		if (writing.current || !canStart || !model.page) return;
		writing.current = true;
		setBusy(true);
		try {
			await position.flush();
			const next = await startReviewSession(
				model.page.revision,
				items
					.filter((item) => hiddenIds.has(item.fileId))
					.map((item) => item.fileId),
				items.map((item) => item.fileId),
				parked,
			);
			setSession(next);
			setIssue("");
		} catch (error) {
			setIssue(errorText(error));
		} finally {
			writing.current = false;
			setBusy(false);
		}
	}
	async function leave() {
		let active = await activeReviewSession();
		if (active?.id === session?.id && active?.status === "complete") {
			await acknowledgeReviewSession(active.id, active.version);
			active = null;
		}
		focusScreening.current = true;
		setIssue("");
		setParked(active);
		setSession(null);
		if (!active) model.reloadReading({ revealHidden: false });
	}
	async function restart() {
		if (
			!parked ||
			writing.current ||
			!window.confirm("검수 결정을 지우고 전체 검수로 돌아가시겠습니까?")
		)
			return;
		writing.current = true;
		setBusy(true);
		try {
			await cancelReviewSession(parked.id, parked.version);
			setParked(null);
			model.reloadReading({ revealHidden: false });
		} catch (error) {
			setIssue(errorText(error));
		} finally {
			writing.current = false;
			setBusy(false);
		}
	}
	if (session)
		return (
			<>
				{issue && <p role="alert">{issue}</p>}
				<ReviewSessionWorkspace
					session={session}
					onSessionChange={setSession}
					onExit={leave}
					onExecuted={onExecuted}
				/>
			</>
		);
	if (!ready)
		return issue ? (
			<div role="alert">
				{issue}{" "}
				<Button
					label="다시 시도"
					onClick={() => setAttempt((value) => value + 1)}
				/>
			</div>
		) : (
			<p role="status">검수 불러오는 중…</p>
		);

	const details = selected && (
		<section
			id="screening-inspector"
			className="screening-inspector"
			ref={inspector}
			tabIndex={-1}
			onKeyDown={deletionShortcut}
			aria-label="작품 정보"
		>
			<BookDetail
				screening
				model={model}
				tagTools={tagTools}
				findMetadata={findMetadata}
				artistDestination={
					selected.preferredArtists?.length || artistIds.has(selected.fileId)
						? {
								planned: artistIds.has(selected.fileId),
								disabled: !canChangeScope,
								toggle: () => void changeArtist(selected.fileId),
							}
						: undefined
				}
				reviewActions={{
					busy: locked,
					hide,
					requestDeletion: (book) => {
						const item = visibleItems.find((row) => row.fileId === book.fileId);
						if (item)
							requestDelete(
								item,
								document.activeElement instanceof HTMLElement
									? document.activeElement
									: null,
							);
					},
				}}
			/>
		</section>
	);

	return (
		<section
			className="review-screening"
			aria-label="신작 전체 검수"
			onKeyDown={deletionShortcut}
			data-total={items.length}
			aria-busy={busy || model.loading}
		>
			<ReviewSteps phase="screening" />
			<header className="review-list-heading">
				<div className="review-list-title">
					<h2 ref={screeningHeading} tabIndex={-1}>
						신작 전체 검수
					</h2>
					<span className="review-totals" role="status">
						{visibleItems.length.toLocaleString("ko-KR")}편
						{hiddenCount > 0 &&
							` · 숨김 ${hiddenCount.toLocaleString("ko-KR")}편`}
					</span>
				</div>
				<div className="screening-controls">
					<Switch
						label="썸네일"
						value={model.showThumbnails}
						onChange={model.setShowThumbnails}
					/>
					<div className="screening-sort">
						<Selector
							label="작품 정렬"
							id="screening-sort"
							isLabelHidden
							size="sm"
							options={sortOptions}
							value={alphabetical ? "title" : model.readingOrder}
							isDisabled={locked}
							onChange={(order) => {
								setAlphabetical(order === "title");
								if (order !== "title") model.setReadingOrder(order);
								position.setSort(order);
								scrollRegion(list.current)?.scrollTo({ top: 0 });
							}}
						/>
					</div>
					<Button
						ref={reloadButton}
						label="다시 불러오기"
						size="sm"
						variant="secondary"
						isDisabled={locked}
						onClick={reload}
					/>
				</div>
			</header>
			{(issue || model.error || model.page?.folderWarning) && (
				<p role="alert">{issue || model.error || model.page?.folderWarning}</p>
			)}
			{model.folderProgress && (
				<ReviewProgress
					label="압축 파일 검사"
					progress={model.folderProgress}
				/>
			)}
			<div className="screening-panes" data-split={!compact && !!selected}>
				<div className="screening-scroll" onScroll={position.onScroll}>
					<ul
						ref={list}
						className="screening-cards"
						aria-label="검수할 신작"
						onFocusCapture={position.onFocus}
					>
						{visibleItems.map((item, index) => (
							<ScreeningCard
								key={item.fileId}
								item={item}
								selected={item.fileId === selected?.fileId}
								artistPlanned={artistIds.has(item.fileId)}
								compact={compact}
								doubleClickTimeMs={doubleClickTimeMs}
								showCover={model.showThumbnails}
								covers={covers}
								tagTools={tagTools}
								onSelect={() => {
									if (item.fileId !== model.selected) model.select(item, false);
								}}
								onDetails={(tags) => openDetails(item, tags)}
								onOpen={() => {
									if (!model.opening) void model.open(item.fileId);
								}}
								onKeyDown={(event) => {
									if (
										event.nativeEvent.isComposing ||
										event.ctrlKey ||
										event.metaKey ||
										event.altKey
									)
										return;
									if (event.key === "Enter") {
										event.preventDefault();
										if (!event.repeat && !model.opening)
											void model.open(item.fileId);
										return;
									}
									const target = (
										{
											ArrowDown: index + 1,
											ArrowUp: index - 1,
											ArrowRight: index + 1,
											ArrowLeft: index - 1,
											Home: 0,
											End: visibleItems.length - 1,
										} as Record<string, number>
									)[event.key];
									if (target !== undefined) {
										event.preventDefault();
										const card = list.current?.children[target];
										card
											?.querySelector<HTMLButtonElement>(workSelector)
											?.focus({ preventScroll: true });
										card?.scrollIntoView({ block: "nearest" });
									}
								}}
							/>
						))}
					</ul>
					{!visibleItems.length && (
						<p role="status">
							{model.loading
								? "불러오는 중…"
								: hiddenCount
									? "숨긴 신작만 있습니다."
									: "검수할 신작이 없습니다."}
						</p>
					)}
				</div>
				{!compact && details}
			</div>
			<ReviewStageFooter
				context={
					<>
						<ReviewRetention
							historyOnly
							model={retention}
							onSettings={onSettings}
						/>
						{parked?.status === "draft" && (
							<Button
								label="검수 결정 초기화"
								size="sm"
								variant="ghost"
								isDisabled={locked}
								onClick={() => void restart()}
							/>
						)}
					</>
				}
			>
				{parked && (
					<Button
						label={
							parked.status === "complete"
								? "실행 결과 보기"
								: scopeChanged
									? "저장한 검수 열기"
									: "이어서 검토"
						}
						variant={scopeChanged ? "secondary" : "primary"}
						isDisabled={locked}
						endContent={!scopeChanged && <Icon icon="chevronRight" size="sm" />}
						onClick={() => void resumeParked()}
					/>
				)}
				{(!parked || scopeChanged) && (
					<Button
						label="남은 작품 보관"
						variant="primary"
						isDisabled={!canStart}
						endContent={<Icon icon="chevronRight" size="sm" />}
						onClick={() => void start()}
					/>
				)}
			</ReviewStageFooter>
			{deleting && (
				<ScreeningDeleteDialog
					key={deleting.item.fileId}
					item={deleting.item}
					focusAction={deleting.keyboard}
					onCancel={() => {
						setDeleting(null);
						requestAnimationFrame(() =>
							deleteOpener.current?.focus({ preventScroll: true }),
						);
					}}
					onDeleted={(receipt) => {
						continueAfterRemoval(deleting.item.fileId);
						setShowDetails(false);
						setInspectorFocus(null);
						const result = model.archiveDeleted(deleting.item.fileId, receipt);
						if (parked?.status === "draft") {
							setBusy(true);
							void activeReviewSession()
								.then(setParked, (error) => setIssue(errorText(error)))
								.finally(() => setBusy(false));
						}
						setDeleting(null);
						setIssue("");
						onArchiveDeleted(receipt.revision, result.updated);
					}}
				/>
			)}
			{compact && (
				<Dialog
					className="book-dialog reading-dialog screening-detail-dialog"
					isOpen={showDetails && !!selected}
					onOpenChange={(open) => {
						if (!open) closeDetails();
					}}
					aria-label="작품 정보"
					width={500}
					maxHeight="90dvh"
					padding={4}
				>
					<Button
						className="detail-close"
						label="상세 닫기"
						size="sm"
						variant="secondary"
						onClick={closeDetails}
					/>
					{showDetails && details}
				</Dialog>
			)}
			{quick && (
				<QuickCurationDialog
					selection={quick}
					onApplied={() => model.onReviewed()}
					onDismiss={() => {
						setQuick(null);
						const opener = quickOpener.current;
						requestAnimationFrame(() => opener?.focus({ preventScroll: true }));
					}}
				/>
			)}
		</section>
	);
}
