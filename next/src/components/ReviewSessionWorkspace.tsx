import { Button } from "@astryxdesign/core/Button";
import { Icon } from "@astryxdesign/core/Icon";
import { Selector } from "@astryxdesign/core/Selector";
import {
	useCallback,
	useEffect,
	useEffectEvent,
	useMemo,
	useRef,
	useState,
} from "react";
import { collectionLabels, errorText } from "../lib/library";
import {
	activeReviewSession,
	type DraftDecision,
	decideReviewCandidate,
	type ReviewCandidate,
	type ReviewSession,
	refreshReviewSession,
	reviewSessionDetail,
	setReviewCursor,
} from "../lib/review-session";
import { ThumbnailQueue } from "../lib/thumbnail-queue";
import BookThumbnail from "./BookThumbnail";
import CandidateDetail from "./ReviewSessionCandidateDetail";
import ReviewSessionSummary from "./ReviewSessionSummary";
import ReviewStageFooter from "./ReviewStageFooter";
import ReviewSteps, { reviewStages } from "./ReviewSteps";
import { useReviewRead } from "./useReviewRead";
import "./review-session.css";
import "./review-detail.css";
import "./review-comparison.css";
import "./review-plan.css";

const steps = reviewStages.filter((stage) => stage[0] !== "screening");
type Phase = ReviewSession["phase"];
const rowsOf = (session: ReviewSession, phase: Phase) =>
	session.candidates.filter((row) => row.phase === phase);
const candidateOrders = [
	{ value: "original", label: "기본순" },
	{ value: "pending", label: "미선택 우선" },
	{ value: "title", label: "제목순" },
];
const titleOrder = new Intl.Collator("ko", {
	numeric: true,
	sensitivity: "base",
});
function mainBook(row: ReviewCandidate) {
	return (
		row.books.find((book) => book.fileId === row.memberFileId) ??
		row.books.find((book) => book.collection === "new") ??
		row.books[0]
	);
}
function orderedCandidates(rows: ReviewCandidate[], order: string) {
	if (order === "pending")
		return [...rows].sort(
			(a, b) => Number(Boolean(a.decision)) - Number(Boolean(b.decision)),
		);
	if (order === "title")
		return [...rows].sort((a, b) =>
			titleOrder.compare(mainBook(a).title, mainBook(b).title),
		);
	return rows;
}
const decisionNames = {
	keepSeparate: "두 판본 별도 보관",
	referRevision: "개정판으로 검토",
	hold: "보류",
	enroll: "시리즈 연결",
	skipSeries: "독립 보관",
};
function decisionLabel(candidate: ReviewCandidate) {
	const decision = candidate.decision;
	if (!decision) return "미선택";
	if (decision.type === "keepSeparate" && candidate.phase === "duplicates")
		return "중복 아님";
	if (decision.type === "keep")
		return `${candidate.books.find((book) => book.fileId === decision.fileId)?.title ?? "선택한 파일"} 보관`;
	return decisionNames[decision.type];
}

type WorkspaceProps = {
	session: ReviewSession;
	onSessionChange: (session: ReviewSession) => void;
	onExit: () => Promise<void>;
	onExecuted: () => void;
};

export default function ReviewSessionWorkspace({
	session,
	onSessionChange,
	onExit,
	onExecuted,
}: WorkspaceProps) {
	const [working, setWorking] = useState(false);
	const [error, setError] = useState("");
	const [covers] = useState(() => new ThumbnailQueue());
	const [editingSummary, setEditingSummary] = useState(false);
	const locked = useRef(false);
	const latest = useRef(session);
	latest.current = session;
	const root = useRef<HTMLElement>(null);
	const heading = useRef<HTMLHeadingElement>(null);
	const pendingFocus = useRef<string | null>(null);
	const phase = session.phase;
	const [order, setOrder] = useState("original");
	const rows = useMemo(() => rowsOf(session, phase), [phase, session]);
	const displayRows = useMemo(
		() => orderedCandidates(rows, order),
		[rows, order],
	);
	const candidateId = session.candidateId;
	const phaseIndex = steps.findIndex(([key]) => key === phase);
	const [, stepLabel] = steps[phaseIndex];
	const priorStage = steps
		.slice(0, phaseIndex)
		.reverse()
		.find(([key]) => rowsOf(session, key).length > 0);
	const followingStage = steps
		.slice(phaseIndex + 1)
		.find(([key]) => key === "summary" || rowsOf(session, key).length > 0);
	const current = rows.find((row) => row.id === candidateId);
	const reviewedCount = rows.filter((row) => row.decision).length;
	const sessionId = session.id;
	const loadDetail = useCallback(
		() =>
			candidateId
				? reviewSessionDetail(sessionId, latest.current.version, candidateId)
				: Promise.resolve(null),
		[sessionId, candidateId],
	);
	const {
		value: detail,
		error: detailError,
		reload: reloadDetail,
	} = useReviewRead(loadDetail);
	const shownDetail = detail?.candidate.id === candidateId ? detail : null;

	async function run(action: () => Promise<void>) {
		if (locked.current) return;
		locked.current = true;
		setWorking(true);
		setError("");
		try {
			await action();
		} catch (reason) {
			setError(errorText(reason));
		} finally {
			setWorking(false);
			locked.current = false;
		}
	}
	function refresh() {
		void run(async () => {
			const current = await activeReviewSession();
			if (!current || current.id !== latest.current.id) {
				await onExit();
				return;
			}
			const updated =
				current.status === "draft"
					? await refreshReviewSession(current.id, current.version)
					: current;
			latest.current = updated;
			onSessionChange(updated);
			if (current.candidateId && current.candidateId === updated.candidateId)
				reloadDetail();
		});
	}
	async function cursor(
		base: ReviewSession,
		next: Phase,
		index = 0,
		id: string | null = null,
		page = 0,
		only = false,
	) {
		const updated = await setReviewCursor(
			base.id,
			base.version,
			next,
			index,
			id,
			page,
			only,
		);
		latest.current = updated;
		onSessionChange(updated);
	}
	function navigate(
		next: Phase,
		index = 0,
		id: string | null = null,
		fromSummary = false,
	) {
		void run(async () => {
			await cursor(latest.current, next, index, id);
			setEditingSummary(fromSummary);
		});
	}
	function back() {
		if (editingSummary) {
			navigate("summary");
			return;
		}
		if (current) pendingFocus.current = current.id;
		navigate(phase, session.index);
	}
	function edit(candidate: ReviewCandidate) {
		navigate(
			candidate.phase,
			rowsOf(session, candidate.phase).findIndex(
				(row) => row.id === candidate.id,
			),
			candidate.id,
			true,
		);
	}
	useEffect(() => {
		if (phase === "summary") return;
		if (candidateId) heading.current?.focus();
		else {
			const buttons = Array.from(
				root.current?.querySelectorAll<HTMLButtonElement>(
					".session-candidate-list button",
				) ?? [],
			);
			const button =
				buttons.find((item) => item.value === pendingFocus.current) ??
				buttons.find(
					(item) =>
						item.value ===
						rowsOf(latest.current, phase)[latest.current.index]?.id,
				);
			(button ?? heading.current)?.focus({ preventScroll: true });
			button?.scrollIntoView({ block: "nearest" });
			pendingFocus.current = null;
		}
	}, [phase, candidateId]);
	const advanceEmpty = useEffectEvent(() => {
		if (followingStage) navigate(followingStage[0]);
	});
	useEffect(() => {
		if (
			session.status === "draft" &&
			phase !== "summary" &&
			!rows.length &&
			!candidateId &&
			!error &&
			!working
		)
			advanceEmpty();
	}, [session.status, phase, rows.length, candidateId, error, working]);
	async function save(decision: DraftDecision | null) {
		if (!current || !shownDetail) return;
		await run(async () => {
			const base = latest.current;
			const updated = await decideReviewCandidate(
				base.id,
				base.version,
				current.id,
				shownDetail.token,
				decision,
			);
			latest.current = updated;
			onSessionChange(updated);
			const after = rowsOf(updated, phase);
			const index = after.findIndex((row) => row.id === current.id);
			const originalIndex = displayRows.findIndex(
				(row) => row.id === current.id,
			);
			const following = [
				...displayRows.slice(originalIndex + 1),
				...displayRows.slice(0, originalIndex),
			];
			const pendingById = new Map(
				after
					.filter((row) => !row.decision && row.id !== current.id)
					.map((row) => [row.id, row]),
			);
			const pending =
				following.map((row) => pendingById.get(row.id)).find(Boolean) ??
				pendingById.values().next().value;
			if (editingSummary) {
				await cursor(updated, "summary");
				setEditingSummary(false);
			} else if (pending) {
				await cursor(updated, phase, after.indexOf(pending), pending.id);
			} else {
				pendingFocus.current = current.id;
				await cursor(updated, phase, Math.max(0, index));
			}
		});
	}
	function previous() {
		if (priorStage) {
			navigate(priorStage[0]);
		} else {
			void run(async () => {
				const base = latest.current;
				if (base.candidateId) await cursor(base, base.phase, base.index);
				await onExit();
			});
		}
	}
	const previousStep = {
		destination: priorStage?.[1] ?? "전체 검수",
		onClick: previous,
	};
	const goToScreening = () => void run(onExit);

	function continueWithoutChange() {
		if (!current) return;
		const index = displayRows.findIndex((row) => row.id === current.id);
		const next = displayRows.slice(index + 1).find((row) => !row.decision);
		if (next) navigate(phase, rows.indexOf(next), next.id);
		else back();
	}
	return (
		<section
			className="review-session"
			data-view={
				phase === "summary" ? "summary" : candidateId ? "detail" : "list"
			}
			ref={root}
			aria-label="신작 단계별 검토"
			onKeyDown={(event) => {
				if (
					event.key === "Escape" &&
					!event.defaultPrevented &&
					!(
						event.target instanceof Element && event.target.closest("dialog")
					) &&
					current &&
					!working
				) {
					event.preventDefault();
					back();
				}
			}}
		>
			<ReviewSteps phase={phase} />
			{error && (
				<div className="session-notice">
					<span role="alert">{error}</span>
					<Button
						label="검수 상태 새로고침"
						variant="secondary"
						isDisabled={working}
						onClick={refresh}
					/>
				</div>
			)}
			{phase === "summary" ? (
				<ReviewSessionSummary
					session={session}
					onEdit={edit}
					previous={previousStep}
					canJumpToScreening={Boolean(priorStage)}
					onRefresh={refresh}
					busy={working}
					onExit={goToScreening}
					onExecuted={onExecuted}
				/>
			) : (
				<>
					<header className="session-heading">
						<div>
							<h2 tabIndex={-1} ref={heading}>
								{current
									? current.phase === "series"
										? `${stepLabel} 상세`
										: mainBook(current).title
									: stepLabel}
							</h2>
							<span className="review-totals">
								{current
									? `${stepLabel} · ${displayRows.findIndex((row) => row.id === candidateId) + 1} / ${rows.length}`
									: `전체 ${rows.length}건 · 선택 ${reviewedCount}건`}
							</span>
						</div>
						<div className="session-actions">
							{candidateId && (
								<Button
									label={editingSummary ? "미리보기로" : "후보 목록"}
									icon={<Icon icon="chevronLeft" size="sm" />}
									size="sm"
									variant="secondary"
									isDisabled={working}
									onClick={back}
								/>
							)}
							{!candidateId && (
								<div className="screening-sort">
									<span aria-hidden="true">정렬</span>
									<Selector
										id="candidate-sort"
										label="후보 정렬"
										isLabelHidden
										size="sm"
										options={candidateOrders}
										value={order}
										onChange={setOrder}
										isDisabled={working}
									/>
								</div>
							)}
						</div>
					</header>
					{candidateId ? (
						<div className="session-detail-scroll" key={candidateId}>
							{current?.reason && (
								<details className="session-reason">
									<summary>후보 선정 근거</summary>
									<p>{current.reason}</p>
								</details>
							)}
							{shownDetail ? (
								<CandidateDetail
									key={shownDetail.candidate.id}
									detail={shownDetail}
									session={session}
									working={working}
									returningToPreview={editingSummary}
									onContinue={continueWithoutChange}
									onRetry={reloadDetail}
									onSave={(decision) => void save(decision)}
									onPage={(page, only) =>
										void run(() =>
											cursor(
												latest.current,
												phase,
												session.index,
												candidateId,
												page,
												only,
											),
										)
									}
								/>
							) : detailError ? (
								<div className="session-notice">
									<span role="alert">{detailError}</span>
									<Button
										label="다시 비교"
										variant="secondary"
										isDisabled={working}
										onClick={refresh}
									/>
								</div>
							) : (
								<p role="status">후보를 불러오는 중…</p>
							)}
						</div>
					) : (
						<ul
							className="session-candidate-list"
							data-pairs={phase !== "series"}
							aria-label={`${stepLabel} 목록`}
						>
							{displayRows.map((row, index) => {
								const first = mainBook(row);
								const other = row.books.find(
									(book) => book.fileId !== first.fileId,
								);
								const counterpart =
									row.phase === "series" ? row.seriesName : other?.title;
								return (
									<li key={row.id}>
										<button
											type="button"
											value={row.id}
											aria-disabled={working}
											onClick={() => navigate(phase, rows.indexOf(row), row.id)}
											onKeyDown={(event) => {
												const buttons = Array.from(
													root.current?.querySelectorAll<HTMLButtonElement>(
														".session-candidate-list button",
													) ?? [],
												);
												const target =
													event.key === "ArrowDown"
														? index + 1
														: event.key === "ArrowUp"
															? index - 1
															: event.key === "Home"
																? 0
																: event.key === "End"
																	? buttons.length - 1
																	: null;
												if (target !== null) {
													event.preventDefault();
													buttons[target]?.focus();
												}
											}}
										>
											<BookThumbnail
												key={first.fileId}
												fileId={first.fileId}
												queue={covers}
											/>
											<span className="candidate-identity">
												<small>
													{row.phase !== "series" &&
													other?.collection === first.collection
														? "파일 A"
														: (collectionLabels[first.collection] ??
															first.collection)}
												</small>
												<strong>{first.title}</strong>
												{row.filenames[first.fileId] &&
													row.filenames[first.fileId] !== first.title && (
														<small className="candidate-filename">
															{row.filenames[first.fileId]}
														</small>
													)}
											</span>
											<span className="candidate-target">
												<small>
													{row.phase === "series"
														? "연결할 시리즈"
														: other?.collection === first.collection
															? "파일 B"
															: other?.collection === "new"
																? "신작"
																: "기존본"}
												</small>
												<strong>{counterpart}</strong>
												{other &&
													row.filenames[other.fileId] &&
													row.filenames[other.fileId] !== counterpart && (
														<small className="candidate-filename">
															{row.filenames[other.fileId]}
														</small>
													)}
											</span>
											<span
												className="session-decision"
												data-decided={!!row.decision}
											>
												{row.decision && <Icon icon="check" size="xsm" />}
												{decisionLabel(row)}
											</span>
											<span className="candidate-chevron" aria-hidden="true">
												<Icon icon="chevronRight" size="sm" />
											</span>
										</button>
									</li>
								);
							})}
						</ul>
					)}
					<ReviewStageFooter
						previous={previousStep}
						onScreening={priorStage ? goToScreening : undefined}
						busy={working}
						context={
							reviewedCount < rows.length && (
								<span className="review-totals">
									미선택 {rows.length - reviewedCount}건 ·{" "}
									{phase === "series" ? "기존 연결 유지" : "두 파일 유지"}
								</span>
							)
						}
					>
						{followingStage && (
							<Button
								label={
									followingStage[0] === "summary"
										? "실행 미리보기"
										: "다음 단계"
								}
								tooltip={followingStage[1]}
								endContent={<Icon icon="chevronRight" size="sm" />}
								variant="primary"
								isDisabled={working}
								onClick={() => navigate(followingStage[0])}
							/>
						)}
					</ReviewStageFooter>
				</>
			)}
		</section>
	);
}
