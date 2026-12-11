import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { Card } from "@astryxdesign/core/Card";
import type { useRetention } from "../app/useRetention";
import { displayPath } from "../lib/library";
import {
	applyRetention,
	loadReviewSetup,
	prepareRetention,
} from "../lib/review";
import { RetentionPlanTable, RetentionQueueTable } from "./RetentionTable";

export default function RetentionPanel({
	model,
	onSettings,
	onClose,
}: {
	model: ReturnType<typeof useRetention>;
	onSettings: () => void;
	onClose: () => void;
}) {
	const {
		onApplied,
		setup,
		setSetup,
		dirty,
		batch,
		setBatch,
		busy,
		error,
		reviewPlan,
		excluded,
		setExcluded,
		prepareButton,
		summary,
		keep,
		candidates,
		selected,
		run,
		exclude,
		revisit,
	} = model;
	const prepared = batch?.state === "prepared";
	const resuming = !prepared && !!batch?.pending;
	const storage = batch?.rootPath ?? setup?.storage.path;
	const canPrepare =
		!busy && !dirty && !!setup?.storage.path && selected.length > 0;
	const canApply =
		!busy &&
		!!batch?.pending &&
		(!prepared || (!dirty && batch.rootPath === setup?.storage.path));

	function closePlan() {
		setBatch(null);
		if (reviewPlan) {
			onClose();
			return;
		}
		(canPrepare ? prepareButton.current : summary.current)?.focus();
	}

	return (
		<section
			className="retention-panel"
			data-storage={setup?.storage.path ? "configured" : "unset"}
			aria-busy={busy}
		>
			<fieldset className="retention-toolbar" aria-label="보관 작업">
				{!reviewPlan && (
					<Button
						label="보관 계획 확인"
						type="button"
						size="sm"
						variant={prepared || resuming ? "secondary" : "primary"}
						ref={prepareButton}
						isDisabled={!canPrepare}
						onClick={() =>
							void run(async () => {
								setBatch(null);
								setBatch(await prepareRetention(selected.map((r) => r.fileId)));
							})
						}
					/>
				)}
				<Button
					label={
						resuming
							? "남은 보관 재개"
							: reviewPlan === "artist"
								? "작가 보관 승인"
								: reviewPlan
									? "보관 시작"
									: "일괄 보관 승인"
					}
					type="button"
					size="sm"
					variant={canApply ? "primary" : "secondary"}
					isDisabled={!canApply}
					aria-describedby={prepared ? "retention-plan-heading" : undefined}
					onClick={() => {
						if (!batch || !canApply) return;
						void run(async () => {
							setBatch(await applyRetention(batch.id));
							onApplied();
							setSetup(await loadReviewSetup());
						});
					}}
				/>
				{batch && (
					<Button
						label="계획 닫기"
						type="button"
						size="sm"
						variant="ghost"
						isDisabled={busy}
						onClick={closePlan}
					/>
				)}
				<Button
					label="관리 저장소 설정"
					type="button"
					size="sm"
					variant="ghost"
					isDisabled={busy}
					onClick={onSettings}
				/>
			</fieldset>
			{!reviewPlan && (
				<div className="retention-summary">
					<h2 ref={summary} tabIndex={-1}>
						보관 대기 {keep.length}개
					</h2>
					{!batch && candidates.length > 0 && (
						<span className="retention-selection-count">
							{selected.length}개 선택
							{keep.length > candidates.length ? " · 처음 200개 표시" : ""}
						</span>
					)}
				</div>
			)}
			<div className="retention-location">
				<strong>관리 저장소</strong>{" "}
				<span>{storage ? displayPath(storage) : "미설정"}</span>
			</div>
			{busy && (
				<p role="status" className="retention-feedback">
					{batch ? "파일 복사·검증 중…" : "보관 정보 확인 중…"}
				</p>
			)}
			{error && (
				<Banner
					className="retention-feedback"
					role="alert"
					status="error"
					title={error}
				/>
			)}
			{batch ? (
				<Card
					className={prepared ? "retention-preview" : "retention-result"}
					role="region"
					padding={2}
					data-state={batch.state}
					aria-labelledby="retention-plan-heading"
				>
					<h2 id="retention-plan-heading">
						{prepared
							? `승인 대상 ${batch.items.length}개`
							: `보관 완료 ${batch.completed}개 · 남은 항목 ${batch.pending}개`}
					</h2>
					{prepared && canApply && (
						<p className="help-text">
							승인하면 표시된 경로로 파일을 이동합니다.
						</p>
					)}
					{batch.artistRetention && <p>보관 분류 · 작가 보관</p>}
					{batch.relinked > 0 && (
						<p className="help-text">
							파일 재연결 {batch.relinked}개 · 이전 원본 정리 여부는
							미확정입니다.
						</p>
					)}
					{batch.issues.length > 0 && (
						<section
							className="retention-issues"
							aria-label="이번 보관에서 제외된 문제 항목"
						>
							<h3>승인에서 제외 {batch.issues.length}개</h3>
							<ul>
								{batch.issues.map((issue) => (
									<li key={issue.fileId} data-file-id={issue.fileId}>
										<strong>{issue.title}</strong>
										<p>{displayPath(issue.path)}</p>
										<p role="alert">{issue.message}</p>
										{!reviewPlan && (
											<Button
												label="선택에서 제외"
												type="button"
												size="sm"
												variant="secondary"
												isDisabled={busy}
												onClick={() => exclude(issue.fileId)}
											/>
										)}
									</li>
								))}
							</ul>
						</section>
					)}
					{batch.items.length > 0 && <RetentionPlanTable items={batch.items} />}
				</Card>
			) : !reviewPlan ? (
				<RetentionQueueTable
					candidates={candidates}
					excluded={excluded}
					busy={busy}
					loading={!setup && !error}
					onSelect={(fileId, checked) => {
						setExcluded((old) => {
							const next = new Set(old);
							if (checked) next.delete(fileId);
							else next.add(fileId);
							return next;
						});
						setBatch(null);
					}}
				/>
			) : null}
			{!reviewPlan && Boolean(setup?.recent.length) && (
				<details>
					<summary>최근 보관 계획</summary>
					<ul>
						{setup?.recent.map((r) => (
							<li key={r.id}>
								<Button
									label={`${r.state === "prepared" ? "승인 전 계획" : r.pending ? "미완료 보관 확인" : "보관 결과 확인"} · ${r.items.length}개`}
									type="button"
									size="sm"
									variant="ghost"
									isDisabled={busy}
									onClick={() => void run(async () => revisit(r.id))}
								/>
							</li>
						))}
					</ul>
				</details>
			)}
		</section>
	);
}
