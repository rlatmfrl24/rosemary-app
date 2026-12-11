import { Card } from "@astryxdesign/core/Card";
import { ProgressBar } from "@astryxdesign/core/ProgressBar";
import { useEffect, useState } from "react";
import type { ReviewWorkProgress } from "../lib/reading";

function formatProgress(completed: number, total: number) {
	return `${completed.toLocaleString()}/${total.toLocaleString()} · ${Math.floor((completed / total) * 100)}%`;
}

export function ReviewLoading({
	progress = null,
	checkingCatalog = false,
}: {
	progress?: ReviewWorkProgress | null;
	checkingCatalog?: boolean;
}) {
	const scanComplete = progress && progress.completed === progress.total;
	const scan = scanComplete ? null : progress;
	const label = checkingCatalog
		? "카탈로그 확인 중"
		: scan
			? "압축 파일 검사 중"
			: scanComplete
				? "작품 목록 불러오는 중"
				: "신규 폴더 확인 중";
	return (
		<div className="review-loading">
			<Card className="review-loading-card" padding={4}>
				<h2>신작 검토 준비 중</h2>
				<ProgressBar
					label={label}
					isIndeterminate={!scan}
					value={scan?.completed}
					max={scan?.total}
					hasValueLabel
					formatValueLabel={formatProgress}
				/>
				<div role="log" aria-label="신작 검토 진행 기록">
					<ul className="review-loading-log">
						<li>
							{checkingCatalog
								? "저장된 장서 정보를 읽고 있습니다."
								: "다운로드 폴더의 파일과 카탈로그 등록 내역을 대조합니다."}
						</li>
						{progress && (
							<li>
								검사 대상 압축 파일 {progress.total.toLocaleString()}개를
								찾았습니다.
							</li>
						)}
						{scanComplete && <li>압축 파일 검사를 마쳤습니다.</li>}
					</ul>
				</div>
			</Card>
		</div>
	);
}

export default function ReviewProgress({
	label,
	progress,
}: {
	label: string;
	progress: ReviewWorkProgress | null;
}) {
	const [dismissed, setDismissed] = useState<ReviewWorkProgress | null>(null);
	useEffect(() => {
		if (!progress?.total || progress.completed !== progress.total) return;
		const timer = setTimeout(() => setDismissed(progress), 1800);
		return () => clearTimeout(timer);
	}, [progress]);
	if (!progress?.total || progress === dismissed) return null;
	return (
		<ProgressBar
			className="review-progress"
			label={label}
			value={progress.completed}
			max={progress.total}
			hasValueLabel
			formatValueLabel={formatProgress}
			variant={progress.completed === progress.total ? "success" : "accent"}
		/>
	);
}
