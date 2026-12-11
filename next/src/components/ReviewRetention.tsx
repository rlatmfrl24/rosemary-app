import { Button } from "@astryxdesign/core/Button";
import { Dialog, DialogHeader } from "@astryxdesign/core/Dialog";
import type { useRetention } from "../app/useRetention";
import RetentionPanel from "./RetentionPanel";

export default function ReviewRetention({
	model,
	fileIds = [],
	reservedSeriesCount = 0,
	revision,
	hiddenFileIds = [],
	disabled = false,
	historyOnly = false,
	onSettings,
}: {
	model: ReturnType<typeof useRetention>;
	fileIds?: readonly string[];
	reservedSeriesCount?: number;
	revision?: number;
	hiddenFileIds?: readonly string[];
	historyOnly?: boolean;
	disabled?: boolean;
	onSettings: () => void;
}) {
	const {
		batch,
		busy,
		dialogOpen,
		reviewPlan,
		setBatch,
		setDialogOpen,
		setReviewPlan,
		showReviewPlan,
		setup,
	} = model;
	const title =
		reviewPlan === "artist"
			? "작가 보관"
			: reviewPlan === "remaining"
				? "남은 작품 보관"
				: "이전 보관 작업";
	function close() {
		setDialogOpen(false);
		if (reviewPlan && !busy)
			setBatch((current) => (current?.state === "prepared" ? null : current));
	}
	function showRemaining() {
		if (busy || disabled || fileIds.length === 0 || revision === undefined)
			return;
		showReviewPlan({ revision, hiddenFileIds, displayedFileIds: fileIds });
	}
	const hasEarlierWork = Boolean(
		model.keep.length || setup?.recent.length || batch,
	);
	function showEarlierWork() {
		if (!busy) setReviewPlan(null);
		setDialogOpen(true);
	}
	return (
		<>
			{reservedSeriesCount > 0 && (
				<small className="reading-context">
					시리즈 후보 {reservedSeriesCount.toLocaleString()}편은 보관 대상에서
					제외됩니다.
				</small>
			)}
			{!historyOnly && (
				<Button
					label="남은 작품 보관"
					size="sm"
					variant="primary"
					isDisabled={busy || disabled || fileIds.length === 0}
					onClick={showRemaining}
				/>
			)}
			{(busy || hasEarlierWork) && (
				<Button
					label={busy ? "보관 작업 보기" : "이전 보관 작업"}
					size="sm"
					variant="secondary"
					onClick={showEarlierWork}
				/>
			)}
			<Dialog
				className="review-retention-dialog"
				isOpen={dialogOpen}
				width="min(96vw, 1000px)"
				maxHeight="90dvh"
				padding={3}
				purpose="form"
				aria-label={title}
				onOpenChange={(open) => {
					if (!open) close();
				}}
			>
				<DialogHeader
					title={title}
					endContent={
						<Button
							label="닫기"
							aria-label="보관 창 닫기"
							size="sm"
							variant="ghost"
							onClick={close}
						/>
					}
				/>
				<RetentionPanel
					model={model}
					onClose={close}
					onSettings={() => {
						close();
						onSettings();
					}}
				/>
			</Dialog>
		</>
	);
}
