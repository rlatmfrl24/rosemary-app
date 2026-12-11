import { Icon } from "@astryxdesign/core/Icon";
import type { ReviewPhase } from "../lib/review-session";
import "./review-layout.css";

export const reviewStages = [
	["screening", "전체 검수", "전체"],
	["duplicates", "중복 후보", "중복"],
	["revisions", "개정판 후보", "개정판"],
	["series", "시리즈 연결", "시리즈"],
	["summary", "최종 미리보기", "미리보기"],
] as const;

export default function ReviewSteps({
	phase,
}: {
	phase: ReviewPhase | "screening";
}) {
	const current = reviewStages.findIndex(([key]) => key === phase);
	return (
		<ol className="review-progress-line" aria-label="검수 단계">
			{reviewStages.map(([key, label, compact], index) => (
				<li
					key={key}
					aria-current={index === current ? "step" : undefined}
					data-past={index < current}
				>
					<span className="progress-marker" aria-hidden="true">
						{index < current ? <Icon icon="check" size="xsm" /> : index + 1}
					</span>
					<span className="progress-name">{label}</span>
					<span className="progress-compact">{compact}</span>
				</li>
			))}
		</ol>
	);
}
