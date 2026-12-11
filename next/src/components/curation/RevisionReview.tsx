import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { useEffect, useState } from "react";
import { errorText } from "../../lib/library";
import {
	type HeldRevisionReport,
	heldRevisions,
} from "../../lib/quick-curation";
import CurationCandidateQueue, {
	type CurationTabProps,
} from "./CurationCandidateQueue";
import CurationCatalogTools from "./CurationCatalogTools";
import HeldRevisionQueue from "./HeldRevisionQueue";

export default function RevisionReview({
	onApplied,
	...catalog
}: CurationTabProps) {
	const [report, setReport] = useState<HeldRevisionReport | null>();
	const [ordinary, setOrdinary] = useState(false);
	const [attempt, setAttempt] = useState(0);
	const [error, setError] = useState("");
	const [settled, setSettled] = useState("");
	const requestKey = `${catalog.revision}/${attempt}`;
	const loading = settled !== requestKey;
	useEffect(() => {
		let active = true;
		setError("");
		void heldRevisions()
			.then(
				(value) => {
					if (active) setReport(value);
				},
				(err) => {
					if (active) setError(errorText(err));
				},
			)
			.finally(() => {
				if (active) setSettled(requestKey);
			});
		return () => {
			active = false;
		};
	}, [requestKey]);
	const refresh = () => setAttempt((n) => n + 1);
	const hasReport = Boolean(report?.rows.length);
	return (
		<section aria-label="개정판 검토" className="revision-review">
			{(hasReport || error) && (
				<fieldset className="quick-actions" aria-label="개정판 후보 출처">
					<Button
						label="자동 정리 보류"
						variant={ordinary ? "secondary" : "primary"}
						size="sm"
						aria-pressed={!ordinary}
						onClick={() => setOrdinary(false)}
					/>
					<Button
						label="일반 후보"
						variant={ordinary ? "primary" : "secondary"}
						size="sm"
						aria-pressed={ordinary}
						onClick={() => setOrdinary(true)}
					/>
				</fieldset>
			)}
			{!ordinary && error && (
				<>
					<Banner title={error} status="error" role="alert" />
					<Button label="다시 시도" onClick={refresh} />
				</>
			)}
			{!ordinary && loading && (
				<p role="status">보류 사유와 현재 파일을 대조하는 중입니다.</p>
			)}
			{!ordinary && report && hasReport && (
				<HeldRevisionQueue
					report={report}
					loading={loading}
					refresh={refresh}
					onApplied={onApplied}
				/>
			)}
			{(ordinary || (report !== undefined && !hasReport && !error)) && (
				<CurationCandidateQueue
					kind="revision"
					revision={catalog.revision}
					onApplied={onApplied}
				>
					<CurationCatalogTools
						{...catalog}
						tools={["history"]}
						historyKinds={[
							"revision",
							"pages_added",
							"revised",
							"edition",
							"related",
						]}
					/>
				</CurationCandidateQueue>
			)}
		</section>
	);
}
