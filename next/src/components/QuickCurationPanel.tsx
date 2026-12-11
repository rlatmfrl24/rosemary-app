import { Button } from "@astryxdesign/core/Button";
import { Tab, TabList } from "@astryxdesign/core/TabList";
import { useState } from "react";
import type { useDuplicateScan } from "../app/useDuplicateScan";
import { quickLabels } from "../lib/quick-curation";
import type { CurationTabProps } from "./curation/CurationCandidateQueue";
import DuplicateTab from "./curation/DuplicateTab";
import MetadataTab from "./curation/MetadataTab";
import RevisionReview from "./curation/RevisionReview";
import SeriesTab from "./curation/SeriesTab";

const tabs = ["series", "metadata"] as const;
const screens = { series: SeriesTab, metadata: MetadataTab };

export default function QuickCurationPanel({
	hashScan,
	...props
}: CurationTabProps & { hashScan: ReturnType<typeof useDuplicateScan> }) {
	const [tab, setTab] = useState<(typeof tabs)[number]>("series");
	const [tool, setTool] = useState<"duplicate" | "revision" | null>(() =>
		window.location.hash === "#review-revisions" ? "revision" : null,
	);
	const Screen = screens[tab];
	return (
		<section className="quick-curation-panel" aria-label="작품 정리">
			<div className="quick-actions">
				<Button
					label={tool ? "검사 닫기" : "중복·개정판 검사"}
					variant="secondary"
					size="sm"
					aria-expanded={tool !== null}
					aria-controls="curation-file-inspection"
					onClick={() => setTool(tool ? null : "duplicate")}
				/>
			</div>
			<section
				id="curation-file-inspection"
				aria-label="중복·개정판 검사"
				hidden={!tool}
			>
				{tool && (
					<>
						<div className="quick-actions">
							<Button
								size="sm"
								variant="secondary"
								label={tool === "revision" ? "중복 목록으로" : "개정판 검토"}
								onClick={() =>
									setTool(tool === "revision" ? "duplicate" : "revision")
								}
							/>
						</div>
						{tool === "revision" ? (
							<RevisionReview {...props} />
						) : (
							<DuplicateTab {...props} hashScan={hashScan} />
						)}
					</>
				)}
			</section>
			{!tool && (
				<>
					<TabList
						className="page-tabs"
						aria-label="작품 정리 분류"
						role="tablist"
						value={tab}
						hasDivider
						onChange={(value) => setTab(value as (typeof tabs)[number])}
					>
						{tabs.map((id) => (
							<Tab
								key={id}
								id={`quick-tab-${id}`}
								panelId={`quick-curation-panel-${id}`}
								value={id}
								label={quickLabels[id]}
								aria-label={quickLabels[id]}
							/>
						))}
					</TabList>
					{tabs.map((id) => (
						<div
							key={id}
							role="tabpanel"
							id={`quick-curation-panel-${id}`}
							aria-labelledby={`quick-tab-${id}`}
							hidden={id !== tab}
						>
							{id === tab && <Screen {...props} />}
						</div>
					))}
				</>
			)}
		</section>
	);
}
