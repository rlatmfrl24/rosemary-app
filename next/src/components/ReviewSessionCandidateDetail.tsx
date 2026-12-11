import { Button } from "@astryxdesign/core/Button";
import { useState } from "react";
import type {
	DraftDecision,
	ReviewDetail,
	ReviewSession,
} from "../lib/review-session";
import ReviewSessionComparison, {
	editionLabels,
} from "./ReviewSessionComparison";

export default function CandidateDetail({
	detail,
	session,
	working,
	returningToPreview,
	onContinue,
	onPage,
	onRetry,
	onSave,
}: {
	detail: ReviewDetail;
	session: ReviewSession;
	working: boolean;
	returningToPreview: boolean;
	onContinue: () => void;
	onPage: (page: number, only: boolean) => void;
	onRetry: () => void;
	onSave: (decision: DraftDecision | null) => void;
}) {
	const { candidate, details } = detail;
	const savedDecision =
		session.candidates.find((row) => row.id === candidate.id)?.decision ?? null;
	const savedKey = JSON.stringify(savedDecision);
	const [edit, setEdit] = useState<{
		from: string;
		choice: DraftDecision;
	} | null>(null);
	const decision = edit?.from === savedKey ? edit.choice : savedDecision;
	const pair = details.type === "files" ? details : null;
	const series = details.type === "series" ? details.plan : null;
	const [readable, setReadable] = useState(false);
	const eligibleKeeper =
		readable &&
		pair?.diff?.complete === true &&
		(candidate.phase === "revisions" ||
			pair.identicalArchive ||
			pair.diff.exact);
	const options: {
		decision: DraftDecision;
		label: string;
		disabled?: boolean;
		consequence?: string;
	}[] = [];
	if (pair) {
		const labels = editionLabels(pair);
		for (const [i, edition] of pair.editions.entries()) {
			options.push({
				decision: { type: "keep", fileId: edition.book.fileId },
				label: `${labels[i]} 보관`,
				consequence: `${labels[1 - i]} 삭제 예정`,
				disabled: !eligibleKeeper || !edition.finalPath,
			});
		}
		options.push({
			decision: { type: "keepSeparate" },
			label:
				candidate.phase === "duplicates" ? "중복 아님" : "두 판본 별도 보관",
		});
		if (
			candidate.phase === "duplicates" &&
			pair.alternative?.kind === "revision"
		)
			options.push({
				decision: { type: "referRevision" },
				label: "개정판으로 검토",
			});
	}
	if (series) {
		options.push({
			decision: { type: "enroll" },
			label: series.replaces
				? `기존 ${series.replaces.position}권 교체`
				: "시리즈 연결",
			consequence: series.replaces?.book.title,
			disabled: !candidate.eligible,
		});
		options.push({
			decision: { type: "skipSeries" },
			label: "독립 보관",
		});
	}
	const match = (value: DraftDecision) =>
		decision?.type === value.type &&
		(value.type !== "keep" ||
			(decision.type === "keep" && decision.fileId === value.fileId));
	const selected = options.find(
		(option) => !option.disabled && match(option.decision),
	);
	const member = candidate.books.find(
		(book) => book.fileId === candidate.memberFileId,
	);
	return (
		<div className="session-detail">
			<div className="session-detail-body">
				<div className="session-evidence">
					{pair && (
						<ReviewSessionComparison
							details={pair}
							pageIndex={session.pageIndex}
							differencesOnly={session.differencesOnly}
							disabled={working}
							onPage={onPage}
							onRetry={onRetry}
							onReadability={setReadable}
						/>
					)}
					{series && (
						<section className="session-series" aria-label="시리즈 구성">
							<header className="series-context">
								<small>{series.seriesId ? "기존 시리즈" : "새 시리즈"}</small>
								<h3>{series.name}</h3>
								<p>{member?.title}</p>
							</header>
							<div className="session-series-slots">
								{[series.before, series.after].map((slots, i) => (
									<section key={i === 0 ? "before" : "after"}>
										<h4>{i === 0 ? "현재 구성" : "이 작품 편입 시"}</h4>
										{slots.length ? (
											<ul>
												{slots.map((slot) => (
													<li
														key={slot.book.fileId}
														data-current={
															slot.book.fileId === candidate.memberFileId
														}
													>
														<b>
															{slot.position == null
																? "순번 미정"
																: `${slot.position}권`}
														</b>{" "}
														{slot.book.title}
													</li>
												))}
											</ul>
										) : (
											<p>등록된 작품 없음</p>
										)}
									</section>
								))}
							</div>
							{(series.issue || series.groupIssue) && (
								<p role="status">{series.groupIssue ?? series.issue}</p>
							)}
						</section>
					)}
				</div>
				<aside className="session-decision-panel" aria-label="후보 결정">
					<fieldset className="session-choices" disabled={working}>
						<legend>검토 결정</legend>
						{options.map((option) => (
							<label
								key={option.label}
								data-disabled={!!option.disabled}
								data-checked={match(option.decision)}
							>
								<input
									type="radio"
									name="candidate-decision"
									checked={match(option.decision)}
									disabled={option.disabled}
									onChange={() =>
										setEdit({ from: savedKey, choice: option.decision })
									}
								/>
								<span className="choice-wording">
									{option.consequence ? (
										<>
											<strong>{option.label}</strong>
											<span className="review-sr-only"> · </span>
											<small>{option.consequence}</small>
										</>
									) : (
										<strong>{option.label}</strong>
									)}
								</span>
							</label>
						))}
					</fieldset>
					{pair &&
						!eligibleKeeper &&
						pair.diff?.complete &&
						candidate.phase === "duplicates" &&
						!pair.identicalArchive &&
						!pair.diff.exact && (
							<p className="choice-hint">
								전체 페이지와 순서가 일치해야 한 파일만 남길 수 있습니다.
							</p>
						)}
					{(savedDecision || selected || !returningToPreview) && (
						<div className="candidate-decision-actions">
							{savedDecision && (
								<Button
									label="선택 지우기"
									variant="ghost"
									isDisabled={working}
									onClick={() => onSave(null)}
								/>
							)}
							{(selected || !returningToPreview) && (
								<Button
									label={
										selected
											? returningToPreview
												? "결정 후 미리보기"
												: "결정 후 다음 후보"
											: "선택 없이 다음 후보"
									}
									variant={selected ? "primary" : "secondary"}
									isDisabled={working}
									onClick={() => {
										if (selected) onSave(selected.decision);
										else onContinue();
									}}
								/>
							)}
						</div>
					)}
				</aside>
			</div>
		</div>
	);
}
