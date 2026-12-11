import { Button } from "@astryxdesign/core/Button";
import { Icon } from "@astryxdesign/core/Icon";
import type { ReactNode } from "react";

export type ReviewPreviousStep = { destination: string; onClick: () => void };

export default function ReviewStageFooter({
	context,
	onScreening,
	previous,
	busy,
	children,
}: {
	context?: ReactNode;
	onScreening?: () => void;
	previous?: ReviewPreviousStep;
	busy?: boolean;
	children?: ReactNode;
}) {
	return (
		<footer className="review-stage-footer">
			{context && <div className="review-stage-context">{context}</div>}
			<div className="review-stage-actions">
				{onScreening && (
					<Button
						label="전체 검수로"
						variant="ghost"
						isDisabled={busy}
						onClick={onScreening}
					/>
				)}
				{previous && (
					<Button
						label="이전 단계"
						tooltip={previous.destination}
						icon={<Icon icon="chevronLeft" size="sm" />}
						variant="secondary"
						isDisabled={busy}
						onClick={previous.onClick}
					/>
				)}
				{children}
			</div>
		</footer>
	);
}
