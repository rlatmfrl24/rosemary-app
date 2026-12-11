import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { useEffect, useState } from "react";
import type { useRandomReview } from "../app/useRandomReview";
import { useStoredArchiveDialog } from "../app/useStoredArchiveDialog";
import { errorText } from "../lib/library";
import { randomReviewScores } from "../lib/personal";
import { type ReadingRecommendation, reasonText } from "../lib/reading";
import type { ArchiveDeletionReceipt } from "../lib/review";
import { canManageStoredArchive } from "../lib/stored-trash";
import ArchiveDeleteDialog from "./ArchiveDeleteDialog";
import PersonalControls from "./PersonalControls";
import RandomReviewMedia from "./RandomReviewMedia";

function ReviewScore({
	label,
	score,
	favorites,
}: {
	label: string;
	score?: ReadingRecommendation;
	favorites?: boolean;
}) {
	return (
		<section className="random-evidence-block">
			<div className="random-score-heading">
				<h3>{label}</h3>
				<strong>{score ? `${score.score.toLocaleString()}점` : "—"}</strong>
			</div>
			{score?.reasons.length ? (
				<ul className="random-score-reasons">
					{score.reasons.map((reason) => (
						<li key={`${reason.kind}:${reason.value}`}>
							<span>
								{favorites
									? `${reason.kind === "saved_artist" ? "같은 작가" : "일치 태그"} · ${reason.value} (${reason.works}작품)`
									: reasonText(reason)}
							</span>
							<span>+{reason.points}</span>
						</li>
					))}
				</ul>
			) : score ? (
				<p>
					{favorites
						? "일치하는 즐겨찾기 이력 없음"
						: "일치하는 보관·선호 이력 없음"}
				</p>
			) : null}
		</section>
	);
}

function RandomReviewEvidence({
	fileId,
	revision,
	presentations,
}: {
	fileId: string;
	revision: number;
	presentations: number;
}) {
	const [result, setResult] = useState<{
		revision: number;
		scores?: Awaited<ReturnType<typeof randomReviewScores>>;
		error?: string;
	}>();
	useEffect(() => {
		let active = true;
		const timer = setTimeout(() => {
			void randomReviewScores(fileId)
				.then((scores) => {
					if (active) setResult({ revision, scores });
				})
				.catch((error) => {
					if (active) setResult({ revision, error: errorText(error) });
				});
		}, 160);
		return () => {
			active = false;
			clearTimeout(timer);
		};
	}, [fileId, revision]);

	const { scores, error } = result?.revision === revision ? result : {};
	const classification = scores
		? scores.favorites.score > 0
			? "즐겨찾기 유사"
			: scores.catalog.score > 0
				? "취향 일치"
				: "분류 근거 부족"
		: error
			? "점수 확인 필요"
			: "계산 중…";
	return (
		<aside className="random-evidence" aria-label="재검토 근거">
			<section className="random-evidence-block">
				<h3>선정 근거</h3>
				<p>보관 장서 · 검토 기록 없음</p>
				<p className="random-presentations">
					제시 {presentations.toLocaleString()}회
				</p>
			</section>
			<section className="random-evidence-block">
				<h3>자동 분류</h3>
				<p>{classification}</p>
			</section>
			<ReviewScore label="카탈로그 추천" score={scores?.catalog} />
			<ReviewScore
				label="즐겨찾기 유사도"
				score={scores?.favorites}
				favorites
			/>
			{error && <Banner role="alert" status="error" title={error} />}
		</aside>
	);
}

export default function RandomReviewPanel({
	model,
	onRemoved,
}: {
	model: ReturnType<typeof useRandomReview>;
	onRemoved: (receipt: ArchiveDeletionReceipt) => void;
}) {
	const {
		revision,
		onChanged,
		active,
		page,
		item,
		busy: drawing,
		error,
		heading,
		draw,
		complete,
		open,
	} = model;
	const disposal = useStoredArchiveDialog(onRemoved);
	const busy = drawing || disposal.busy || Boolean(disposal.confirmation);
	const detail = item?.entry;
	const canRemove = detail && canManageStoredArchive(detail);
	return (
		<section
			className="random-review"
			aria-label="보관 장서 재검토"
			aria-busy={busy}
		>
			{active && (
				<>
					<fieldset className="random-toolbar" aria-label="재검토 작업">
						<Button
							label="다음 작품"
							size="sm"
							variant="primary"
							isDisabled={busy || (!error && (page?.total ?? 0) < 2)}
							onClick={() => void draw()}
						/>
						<Button
							label="검토 완료"
							size="sm"
							variant="secondary"
							isDisabled={busy || !detail}
							onClick={() => void complete()}
						/>
						{page && (
							<span className="random-pending-count">
								미검토 작품 {page.total.toLocaleString()}개
							</span>
						)}
					</fieldset>
					{drawing && !detail && (
						<p className="random-feedback" role="status">
							작품 확인 중…
						</p>
					)}
					{(error || (disposal.error && !disposal.confirmation)) && (
						<Banner
							className="random-feedback"
							role="alert"
							status="error"
							title={error || disposal.error}
						/>
					)}
					{item && detail && (
						<article
							key={detail.fileId}
							className="random-book"
							data-file-id={detail.fileId}
							aria-labelledby="random-book-title"
							aria-keyshortcuts={canRemove ? "Delete Shift+Delete" : undefined}
							onKeyDown={(event) => {
								if (
									!canRemove ||
									busy ||
									event.key !== "Delete" ||
									event.repeat ||
									event.ctrlKey ||
									event.metaKey ||
									event.altKey ||
									event.nativeEvent.isComposing
								)
									return;
								event.preventDefault();
								disposal.request(
									detail.fileId,
									event.shiftKey ? "purge" : "trash",
								);
							}}
						>
							<header className="random-book-header">
								<div className="random-book-identity">
									<h2
										id="random-book-title"
										className="random-work-title"
										ref={heading}
										tabIndex={-1}
									>
										{detail.title}
									</h2>
									<p className="random-artist">
										{detail.artists.join(", ") || "작가 미상"}
									</p>
								</div>
								<PersonalControls
									fileId={detail.fileId}
									revision={revision}
									onChanged={onChanged}
									disabled={busy}
									viewerAction={
										<Button
											label="반디뷰로 열기"
											size="sm"
											variant="primary"
											isDisabled={busy}
											onClick={() => void open()}
										/>
									}
									afterActions={
										canRemove && (
											<>
												<Button
													label="휴지통"
													aria-label="휴지통으로 이동"
													size="sm"
													variant="secondary"
													tooltip="Del · 휴지통으로 이동"
													aria-keyshortcuts="Delete"
													isDisabled={busy}
													onClick={() =>
														disposal.request(detail.fileId, "trash")
													}
												/>
												<Button
													label="영구삭제"
													aria-label="파일 영구삭제"
													size="sm"
													variant="destructive"
													tooltip="Shift+Del · 파일 영구삭제"
													aria-keyshortcuts="Shift+Delete"
													isDisabled={busy}
													onClick={() =>
														disposal.request(detail.fileId, "purge")
													}
												/>
											</>
										)
									}
								/>
							</header>
							<div className="random-workspace">
								<RandomReviewMedia
									fileId={detail.fileId}
									format={detail.format}
								/>
								<RandomReviewEvidence
									fileId={detail.fileId}
									revision={revision}
									presentations={item.presentations}
								/>
							</div>
						</article>
					)}
					{!busy && page && !item && (
						<h2
							className="random-empty"
							ref={heading}
							tabIndex={-1}
							role="status"
						>
							검토 기록이 없는 보관 작품이 없습니다.
						</h2>
					)}
				</>
			)}
			<ArchiveDeleteDialog
				deletion={disposal.confirmation}
				action={disposal.confirmation?.action}
				busy={disposal.busy}
				error={disposal.error}
				onCancel={disposal.cancel}
				onConfirm={disposal.confirm}
			/>
		</section>
	);
}
