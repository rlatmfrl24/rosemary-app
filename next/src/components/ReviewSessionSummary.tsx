import { Button } from "@astryxdesign/core/Button";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { errorText } from "../lib/library";
import {
	approveReviewExecution,
	getReviewExecution,
	prepareReviewExecution,
	type ReviewCandidate,
	type ReviewSession,
	resumeReviewExecution,
} from "../lib/review-session";
import PreviewTable, { PlanPath } from "./ReviewPlanTable";
import ReviewStageFooter, {
	type ReviewPreviousStep,
} from "./ReviewStageFooter";
import { useReviewRead } from "./useReviewRead";

const kinds = {
	retain: "보관",
	trash: "휴지통 이동",
	keep: "파일 유지",
	series: "시리즈 연결",
	relation: "관계 기록",
	defer: "보류",
	rereview: "재검토",
};
const statuses = {
	pending: "대기",
	completed: "완료",
	deferred: "보류",
	rereview: "재검토",
	failed: "실패",
};

export default function ReviewSessionSummary({
	session,
	onEdit,
	onRefresh,
	previous,
	canJumpToScreening,
	onExit,
	onExecuted,
	busy,
}: {
	session: ReviewSession;
	onEdit: (candidate: ReviewCandidate) => void;
	onRefresh: () => void;
	previous: ReviewPreviousStep;
	canJumpToScreening: boolean;
	onExit: () => void;
	onExecuted: () => void;
	busy: boolean;
}) {
	const loadPlan = useCallback(
		() =>
			session.executionId
				? getReviewExecution(session.executionId)
				: prepareReviewExecution(session.id, session.version),
		[session.executionId, session.id, session.version],
	);
	const {
		value: plan,
		setValue: setPlan,
		error,
		setError,
		reload,
	} = useReviewRead(loadPlan);
	const [working, setWorking] = useState(false);
	const running = useRef(false);
	const heading = useRef<HTMLHeadingElement>(null);
	const prepared = plan?.state === "prepared";
	const draft = session.status === "draft";
	const viewingDraft = draft && (!plan || prepared);
	const disabled = working || busy;
	const visibleItems = useMemo(() => {
		const excluded = new Set(session.excludedFileIds);
		return (plan?.items ?? []).filter(
			(item) =>
				!prepared ||
				item.kind !== "defer" ||
				item.status !== "deferred" ||
				!!item.error ||
				!excluded.has(item.fileId),
		);
	}, [plan, prepared, session.excludedFileIds]);
	const resumable =
		plan?.state === "running" ||
		(plan?.state === "partial" &&
			plan.items.some(
				(item) => item.status === "pending" || item.status === "failed",
			));
	const stale =
		prepared &&
		plan.items.some(
			(row) =>
				row.status === "rereview" || row.kind === "rereview" || !!row.error,
		);
	useEffect(() => {
		heading.current?.focus();
	}, []);
	async function execute() {
		if (!plan || stale || busy || running.current) return;
		running.current = true;
		setWorking(true);
		setError("");
		try {
			const result = prepared
				? await approveReviewExecution(plan.id)
				: await resumeReviewExecution(plan.id);
			setPlan(result);
			if (result.state !== "prepared") onExecuted();
			heading.current?.focus();
		} catch (reason) {
			setError(errorText(reason));
			try {
				const current = await getReviewExecution(plan.id);
				setPlan(current);
				if (current.state !== "prepared") onExecuted();
			} catch {
				/* Preserve the last receipt so the same approval can be retried. */
			}
		} finally {
			running.current = false;
			setWorking(false);
		}
	}

	return (
		<section
			className="session-summary"
			aria-busy={working || (!plan && !error)}
		>
			<header className="session-heading">
				<h2 tabIndex={-1} ref={heading}>
					{viewingDraft ? "최종 미리보기" : "실행 결과"}
				</h2>
			</header>
			{(error || stale) && (
				<div className="session-notice">
					{error && (
						<p className="session-error" role="alert">
							{error}
						</p>
					)}
					{!plan ? (
						<Button
							label={draft ? "미리보기 다시 불러오기" : "결과 다시 불러오기"}
							variant="secondary"
							isDisabled={disabled}
							onClick={draft ? onRefresh : reload}
						/>
					) : (
						viewingDraft && (
							<Button
								label="다시 비교"
								variant="secondary"
								isDisabled={disabled}
								onClick={onRefresh}
							/>
						)
					)}
				</div>
			)}
			{!plan && !error && (
				<div className="plan-loading" role="status">
					<p>
						{draft
							? `${session.scope.length}편의 보관 경로와 결정을 확인하는 중…`
							: "실행 결과를 불러오는 중…"}
					</p>
					<div aria-hidden="true">
						{[0, 1, 2].map((line) => (
							<i key={line} />
						))}
					</div>
				</div>
			)}
			{plan && (
				<>
					{!prepared && (
						<div className="session-counts">
							{Object.entries(statuses).map(([id, label]) => {
								const count = visibleItems.filter(
									(item) => item.status === id,
								).length;
								return count ? (
									<span key={id}>
										{label} <b>{count}</b>
									</span>
								) : null;
							})}
						</div>
					)}
					{prepared ? (
						<PreviewTable
							items={visibleItems}
							candidates={session.candidates}
							disabled={disabled}
							onEdit={onEdit}
						/>
					) : (
						<section className="session-results" aria-label="항목별 실행 결과">
							{(
								[
									"failed",
									"rereview",
									"pending",
									"deferred",
									"completed",
								] as const
							).map((status) => {
								const items = plan.items.filter((row) => row.status === status);
								if (!items.length) return null;
								return (
									<section
										className="session-result-group"
										data-status={status}
										key={status}
									>
										<h3>
											{statuses[status]} <span>{items.length}</span>
										</h3>
										<ul>
											{items.map((item) => (
												<li key={item.key}>
													<div>
														<small>
															{kinds[item.kind]}
															{kinds[item.kind] !== statuses[status] &&
																` · ${statuses[status]}`}
														</small>
														<strong>{item.title}</strong>
													</div>
													<div>
														<span>{item.detail}</span>
														{item.error && (
															<span className="session-error">
																{item.error}
															</span>
														)}
														<PlanPath label="원본" path={item.sourcePath} />
														{item.targetPath &&
															item.targetPath !== item.sourcePath && (
																<PlanPath label="대상" path={item.targetPath} />
															)}
													</div>
												</li>
											))}
										</ul>
									</section>
								);
							})}
						</section>
					)}
				</>
			)}
			<ReviewStageFooter
				previous={viewingDraft ? previous : undefined}
				onScreening={viewingDraft && canJumpToScreening ? onExit : undefined}
				busy={disabled}
				context={
					working && (
						<span className="review-totals" role="status">
							실행 중…
						</span>
					)
				}
			>
				{viewingDraft ? (
					<Button
						label="승인하고 적용"
						variant="primary"
						isDisabled={disabled || !prepared || stale}
						onClick={() => void execute()}
					/>
				) : (
					<>
						<Button
							label={plan && !resumable ? "검토 마치기" : "전체 검수로"}
							variant={plan && !resumable ? "primary" : "secondary"}
							isDisabled={disabled}
							onClick={onExit}
						/>
						{resumable && (
							<Button
								label={
									plan.state === "running"
										? "실행 이어가기"
										: "미완료 항목 다시 시도"
								}
								variant="primary"
								isDisabled={disabled}
								onClick={() => void execute()}
							/>
						)}
					</>
				)}
			</ReviewStageFooter>
		</section>
	);
}
