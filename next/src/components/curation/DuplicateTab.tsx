import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { ProgressBar } from "@astryxdesign/core/ProgressBar";
import type { useDuplicateScan } from "../../app/useDuplicateScan";
import CurationCandidateQueue, {
	type CurationTabProps,
} from "./CurationCandidateQueue";
import CurationCatalogTools from "./CurationCatalogTools";

export default function DuplicateTab({
	onApplied,
	hashScan,
	...catalog
}: CurationTabProps & { hashScan: ReturnType<typeof useDuplicateScan> }) {
	const { busy, error, progress, report, start } = hashScan;
	return (
		<CurationCandidateQueue
			kind="duplicate"
			revision={catalog.revision}
			onApplied={onApplied}
			refreshLabel="목록 새로고침"
			toolbar={
				<Button
					label="파일 해시 검사"
					variant="primary"
					size="sm"
					isDisabled={busy}
					onClick={() => void start()}
				/>
			}
			feedback={
				<>
					{busy && (
						<ProgressBar
							label="파일 해시 검사 중"
							isIndeterminate={!progress?.total}
							value={progress?.completed}
							max={progress?.total || undefined}
							hasValueLabel={Boolean(progress?.total)}
							formatValueLabel={(value, max) =>
								`${value.toLocaleString()} / ${max.toLocaleString()}개`
							}
						/>
					)}
					{error && <Banner title={error} status="error" role="alert" />}
					{report && (
						<p role="status">
							SHA-256 일치 {report.groups.toLocaleString()}묶음 · 중복 복사본{" "}
							{report.copies.toLocaleString()}개
							{report.skipped > 0 &&
								` · 확인할 수 없는 파일 ${report.skipped.toLocaleString()}개`}
						</p>
					)}
				</>
			}
		>
			<CurationCatalogTools
				{...catalog}
				tools={["history"]}
				historyKinds={["duplicate"]}
			/>
		</CurationCandidateQueue>
	);
}
