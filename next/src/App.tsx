import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { Card } from "@astryxdesign/core/Card";
import { listen } from "@tauri-apps/api/event";
import {
	lazy,
	Suspense,
	useCallback,
	useEffect,
	useLayoutEffect,
	useRef,
	useState,
} from "react";
import {
	type AppPage,
	type SettingsSection,
	settingsSections,
} from "./app/navigation";
import { useDuplicateScan } from "./app/useDuplicateScan";
import { useIntake } from "./app/useIntake";
import { useLibrary } from "./app/useLibrary";
import { useRandomReview } from "./app/useRandomReview";
import { useRecovery } from "./app/useRecovery";
import { useRetention } from "./app/useRetention";
import { useSeries } from "./app/useSeries";
import IntakePanel from "./components/IntakePanel";
import { ReviewLoading } from "./components/ReviewProgress";
import WorkspaceShell from "./components/WorkspaceShell";
import { type CatalogStatus, loadCatalog } from "./lib/catalog";
import { initialCreatorView } from "./lib/creator-shelves";
import type { GroupFilter } from "./lib/curation";
import { intakeStatus } from "./lib/intake";
import { errorText } from "./lib/library";
import type { QuickResult } from "./lib/quick-curation";
import type { ArchiveDeletionReceipt } from "./lib/review";
import { hasUnfinishedReview } from "./lib/review-session";

const Tab = lazy(() =>
	import("@astryxdesign/core/TabList").then(({ Tab }) => ({ default: Tab })),
);
const TabList = lazy(() =>
	import("@astryxdesign/core/TabList").then(({ TabList }) => ({
		default: TabList,
	})),
);
const CurationPanel = lazy(() => import("./components/QuickCurationPanel"));
const CreatorShelves = lazy(() => import("./components/CreatorShelves"));
const IntakeSettingsForm = lazy(
	() => import("./components/IntakeSettingsForm"),
);
const DownloadSoundSettings = lazy(
	() => import("./components/DownloadSoundSettings"),
);
const LibraryBrowser = lazy(() => import("./components/LibraryBrowser"));
const ReviewWorkspace = lazy(() => import("./components/ReviewWorkspace"));
const RandomReviewPanel = lazy(() => import("./components/RandomReviewPanel"));
const RecoveryPanel = lazy(() => import("./components/RecoveryPanel"));
const SeriesBrowser = lazy(() => import("./components/SeriesBrowser"));
const StoredTrashPanel = lazy(() => import("./components/StoredTrashPanel"));
const PathsSettings = lazy(() => import("./components/PathsSettings"));

const loadingView = (
	<p className="workspace-loading" role="status">
		화면을 불러오고 있습니다…
	</p>
);

export default function App() {
	const [page, setPage] = useState<AppPage>(() =>
		window.location.hash === "#review-revisions" ? "curation" : "intake",
	);
	const [reviewEntry, setReviewEntry] = useState(0);
	const restoreOnStartup = useRef(window.location.hash === "");
	const catalogReady = useRef(false);
	const [section, setSection] = useState<SettingsSection>("paths");
	const [catalog, setCatalog] = useState<CatalogStatus | null>(null);
	const [error, setError] = useState("");
	const [refreshing, setRefreshing] = useState(false);
	const [revision, setRevision] = useState(0);
	const [readingRevision, setReadingRevision] = useState(0);
	const [libraryRevision, setLibraryRevision] = useState(0);
	const [group, setGroup] = useState<GroupFilter | null>(null);
	const [libraryTab, setLibraryTab] = useState("all");
	const [artistView, setArtistView] = useState(initialCreatorView);
	const [fromCreator, setFromCreator] = useState(false);
	const [allSeries, setAllSeries] = useState(false);
	const showSeriesIndex = libraryTab === "artists" && allSeries;
	const content = useRef<HTMLDivElement>(null);
	const scrolls = useRef<Record<string, { main: number; list: number }>>({});
	const serial = useRef(0);
	const key =
		page +
		(page === "settings" ? section : page === "library" ? libraryTab : "");
	const refresh = useCallback(async (showLoading = true) => {
		const ticket = ++serial.current;
		if (showLoading) setRefreshing(true);
		try {
			const c = await loadCatalog();
			if (ticket === serial.current) {
				setCatalog(c);
				setError("");
				if (!catalogReady.current) {
					catalogReady.current = true;
					if (restoreOnStartup.current) {
						void hasUnfinishedReview()
							.then((pending) => {
								if (pending && restoreOnStartup.current) setPage("review");
							})
							.catch((error) => {
								if (restoreOnStartup.current) setError(errorText(error));
							});
					}
				}
			}
		} catch (e) {
			if (ticket === serial.current) setError(errorText(e));
		} finally {
			if (ticket === serial.current) setRefreshing(false);
		}
	}, []);
	const changed = useCallback(() => {
		setRevision((v) => v + 1);
		setReadingRevision((v) => v + 1);
		setLibraryRevision((v) => v + 1);
		void refresh();
	}, [refresh]);
	useEffect(() => {
		let active = true;
		let stop: (() => void) | undefined;
		void (async () => {
			try {
				const unsubscribe = await listen("stored-trash-changed", () => {
					if (active) changed();
				});
				if (active) stop = unsubscribe;
				else unsubscribe();
			} finally {
				if (active) void refresh();
			}
		})().catch(() => {});
		return () => {
			active = false;
			stop?.();
		};
	}, [refresh, changed]);
	const settings = page === "settings" ? section : null;
	function remember() {
		restoreOnStartup.current = false;
		scrolls.current[key] = {
			main: content.current?.scrollTop ?? 0,
			list: document.querySelector(".book-list")?.scrollTop ?? 0,
		};
	}
	function navigate(next: AppPage) {
		remember();
		if (next === "review" && page === "review")
			setReviewEntry((entry) => entry + 1);
		setPage(next);
		if (catalog && next === "intake" && page !== next)
			void intake.refreshQueue();
	}
	function openSettings(next: SettingsSection) {
		remember();
		setSection(next);
		setPage("settings");
	}
	const intake = useIntake({
		catalogReady: catalog !== null,
		onChanged: changed,
	});
	const duplicateScan = useDuplicateScan(changed);
	const retention = useRetention({
		revision,
		active: page === "review" || settings === "paths",
		onApplied: changed,
	});
	function invalidatePreview() {
		retention.setBatch((b) => (b?.state === "prepared" ? null : b));
	}
	async function restored() {
		intake.resetAfterRestore();
		retention.setBatch(null);
		retention.setDialogOpen(false);
		library.reloadReading({ resetView: true });
		review.reloadReading({ resetView: true });
		changed();
		await intakeStatusRefresh();
	}
	async function intakeStatusRefresh() {
		try {
			const status = await intakeStatus();
			intake.publish(status);
			intake.edit(status.settings);
			intake.setFileKey("");
			intake.setFilePath("");
		} catch (e) {
			intake.setError(errorText(e));
		}
	}
	const recovery = useRecovery({
		revision,
		active: settings === "recovery",
		onApplied: restored,
	});
	const library = useLibrary({
		revision,
		queryRevision: libraryRevision,
		onReviewed: changed,
		onReviewSaved: invalidatePreview,
		group,
		onClearGroup: () => setGroup(null),
		mode: "library",
		active:
			page === "library" &&
			["all", "favorites"].includes(libraryTab) &&
			!!catalog,
	});
	const review = useLibrary({
		revision,
		queryRevision: readingRevision,
		onReviewed: changed,
		onReviewSaved: invalidatePreview,
		group: null,
		onClearGroup: () => {},
		mode: "review",
		active: page === "review" && !!catalog,
		includeHiddenInReadingQueue: true,
	});
	const random = useRandomReview({
		revision,
		active: page === "random" && !!catalog,
		onChanged: changed,
	});
	function storedArchiveChanged(receipt: ArchiveDeletionReceipt) {
		invalidatePreview();
		archiveDeleted("library", receipt.revision, false);
	}
	function archiveDeleted(
		mode: "review" | "library",
		databaseRevision: number,
		queueUpdated: boolean,
	) {
		void intake.refreshAfterArchiveDeletion(databaseRevision);
		if (!queueUpdated) {
			changed();
			return;
		}
		setRevision((value) => value + 1);
		if (mode === "review") setLibraryRevision((value) => value + 1);
		else setReadingRevision((value) => value + 1);
		void refresh(false);
	}
	function quickApplied(outcome: QuickResult) {
		if (outcome.action.type === "keep") {
			invalidatePreview();
			void intake.refreshAfterArchiveDeletion(outcome.revision);
		}
		setRevision((value) => value + 1);
		setReadingRevision((value) => value + 1);
		if (outcome.state !== "held") setLibraryRevision((value) => value + 1);
		void refresh(false);
	}
	const tagTools = {
		settings: intake.status?.settings ?? null,
		disabled: intake.busy,
		onUpdate: intake.saveTagPreference,
	};
	function openLibrary(g?: GroupFilter, fileId?: string) {
		remember();
		setFromCreator(false);
		setGroup(g ?? null);
		setLibraryTab("all");
		library.invalidate();
		library.setText("");
		library.setCatalogOrder("title");
		library.setCollection("all");
		library.setFavoritesOnly(false);
		if (fileId) library.select({ fileId });
		setPage("library");
	}
	function openCreatorBook(g?: GroupFilter, fileId?: string) {
		openLibrary(g, fileId);
		setFromCreator(true);
	}
	const series = useSeries({
		revision,
		active: page === "library" && showSeriesIndex && !!catalog,
	});
	useLayoutEffect(() => {
		document
			.getElementById(`workspace-title-${page}`)
			?.focus({ preventScroll: true });
	}, [page]);
	useLayoutEffect(() => {
		const saved = scrolls.current[key];
		if (content.current) content.current.scrollTop = saved?.main ?? 0;
		const list = document.querySelector(".book-list");
		if (list && page !== "library") list.scrollTop = saved?.list ?? 0;
	}, [key, page]);
	const jobs = [
		{
			id: "review" as AppPage,
			label: "보관",
			busy: retention.busy,
			error: retention.error,
			detail: retention.busy
				? "복사·검증 중"
				: retention.batch?.state === "prepared"
					? "승인 대기"
					: retention.batch
						? `완료 ${retention.batch.completed} · 남은 ${retention.batch.pending}`
						: "",
		},
		{
			id: "settings" as AppPage,
			label: "복원",
			busy: recovery.busy,
			error: recovery.error,
			detail: recovery.busy ? "파일 대조·복원 중" : recovery.message,
		},
	];
	return (
		<WorkspaceShell
			page={page}
			ready={!!catalog}
			refreshing={refreshing}
			fileCount={catalog?.catalog.files}
			onNavigate={navigate}
			onRefresh={() => void refresh()}
			contentRef={content}
			activity={
				<section
					className="workspace-jobs"
					aria-label="진행 작업"
					aria-live="polite"
				>
					{jobs
						.filter(
							(j) =>
								(j.busy || j.error || j.detail) &&
								!(
									j.id === "review" &&
									page === "review" &&
									retention.dialogOpen
								),
						)
						.map((j) => (
							<Button
								key={j.label}
								size="sm"
								variant="ghost"
								label={`${j.label} ${j.error || j.detail}`}
								className={j.error ? "job-error" : ""}
								onClick={() => {
									if (j.id === "settings") openSettings("recovery");
									else {
										retention.setDialogOpen(true);
										navigate("review");
									}
								}}
							>
								<strong>{j.label}</strong>
								<span>{j.error ? `확인 필요: ${j.error}` : j.detail}</span>
							</Button>
						))}
				</section>
			}
		>
			<fieldset
				className="workspace-page"
				data-page={page}
				disabled={recovery.busy}
			>
				{error && <Banner status="error" title={error} role="alert" />}
				{page === "review" && catalog?.deletionError && (
					<Banner
						role="alert"
						status="error"
						title={`파일 영구삭제를 마치지 못했습니다. ${catalog.deletionError}`}
					/>
				)}
				{!catalog &&
					!error &&
					(page === "review" ? (
						<ReviewLoading checkingCatalog />
					) : (
						<p role="status">카탈로그를 확인하고 있습니다…</p>
					))}
				{page === "intake" && (
					<IntakePanel
						model={intake}
						onSettings={() => openSettings("intake")}
						onPaths={() => openSettings("paths")}
					/>
				)}
				<Suspense
					fallback={
						page === "review" ? (
							<ReviewLoading progress={review.folderProgress} />
						) : (
							loadingView
						)
					}
				>
					{page === "review" && catalog && (
						<ReviewWorkspace
							key={reviewEntry}
							retention={retention}
							onSettings={() => openSettings("paths")}
							model={review}
							onArchiveDeleted={(revision, updated) =>
								archiveDeleted("review", revision, updated)
							}
							onExecuted={changed}
							tagTools={tagTools}
						/>
					)}
					{page === "library" && catalog && (
						<>
							<TabList
								className="page-tabs"
								aria-label="장서 보기"
								role="tablist"
								hasDivider
								value={libraryTab}
								onChange={(id) => {
									if (libraryTab === id) return;
									remember();
									setFromCreator(false);
									setLibraryTab(id);
									if (id === "all" || id === "favorites") {
										library.invalidate();
										library.setFavoritesOnly(id === "favorites");
									}
								}}
							>
								{Object.entries({
									all: "전체",
									favorites: "즐겨찾기",
									artists: "작가/서클",
									trash: "휴지통",
								}).map(([id, label]) => (
									<Tab
										key={id}
										id={`library-tab-${id}`}
										value={id}
										label={label}
										aria-label={label}
										panelId="library-view"
									/>
								))}
							</TabList>
							{fromCreator && libraryTab === "all" && (
								<Button
									className="creator-return"
									label={
										allSeries
											? "전체 시리즈로 돌아가기"
											: "작가/서클 서가로 돌아가기"
									}
									size="sm"
									variant="ghost"
									onClick={() => {
										remember();
										setFromCreator(false);
										setLibraryTab("artists");
									}}
								/>
							)}
							<div
								role="tabpanel"
								id="library-view"
								className={
									["all", "favorites"].includes(libraryTab)
										? "library-card-view"
										: undefined
								}
								aria-labelledby={`library-tab-${libraryTab}`}
							>
								<Suspense fallback={loadingView}>
									{showSeriesIndex ? (
										<SeriesBrowser
											model={series}
											onGroup={openCreatorBook}
											onBack={() => {
												setAllSeries(false);
												requestAnimationFrame(() =>
													document
														.querySelector<HTMLButtonElement>(
															".creator-index button",
														)
														?.focus(),
												);
											}}
										/>
									) : libraryTab === "artists" ? (
										<CreatorShelves
											revision={revision}
											view={artistView}
											onView={setArtistView}
											onChanged={changed}
											onLibrary={openCreatorBook}
											onSeries={() => setAllSeries(true)}
										/>
									) : libraryTab === "trash" ? (
										<StoredTrashPanel
											revision={revision}
											onChanged={storedArchiveChanged}
										/>
									) : (
										<LibraryBrowser
											model={library}
											tagTools={tagTools}
											onArchiveDeleted={(databaseRevision, updated) =>
												archiveDeleted("library", databaseRevision, updated)
											}
										/>
									)}
								</Suspense>
							</div>
						</>
					)}
					{page === "random" && catalog && (
						<RandomReviewPanel
							model={random}
							onRemoved={storedArchiveChanged}
						/>
					)}
					{page === "curation" && catalog && (
						<CurationPanel
							revision={revision}
							hashScan={duplicateScan}
							onChanged={changed}
							onGroup={openLibrary}
							onApplied={quickApplied}
						/>
					)}
					{page === "settings" && (
						<>
							<TabList
								className="page-tabs"
								aria-label="설정 항목"
								role="tablist"
								hasDivider
								value={section}
								onChange={(id) => openSettings(id as SettingsSection)}
							>
								{Object.entries(settingsSections).map(([id, label]) => (
									<Tab
										key={id}
										id={`settings-tab-${id}`}
										value={id}
										label={label}
										aria-label={label}
										panelId="settings-view"
									/>
								))}
							</TabList>
							<Card
								className="settings-page"
								role="tabpanel"
								id="settings-view"
								aria-labelledby={`settings-tab-${section}`}
								data-section={section}
								padding={4}
							>
								<Suspense fallback={loadingView}>
									{section === "paths" && (
										<PathsSettings
											intake={intake}
											retention={retention}
											catalog={catalog}
										/>
									)}
									{section === "intake" && (
										<IntakeSettingsForm model={intake} />
									)}
									{section === "notifications" && <DownloadSoundSettings />}
									{section === "recovery" && (
										<fieldset disabled={intake.busy || retention.busy}>
											{(intake.busy || retention.busy) && (
												<p role="status" className="help-text">
													진행 중인 작업을 마치거나 수집을 중단한 뒤 복원할 수
													있습니다.
												</p>
											)}
											<RecoveryPanel model={recovery} />
										</fieldset>
									)}
								</Suspense>
							</Card>
						</>
					)}
				</Suspense>
			</fieldset>
		</WorkspaceShell>
	);
}
