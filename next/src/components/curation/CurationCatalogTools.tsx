import { Button } from "@astryxdesign/core/Button";
import { useState } from "react";
import { useCuration } from "../../app/useCuration";
import type { RelationKind } from "../../lib/curation";
import CurationPanel from "../CurationPanel";
import type { CurationTabProps } from "./CurationCandidateQueue";

const catalogTools = {
	history: { label: "기존 승인·거절 기록", views: ["accepted", "rejected"] },
	series: { label: "등록 시리즈 관리", views: ["series"] },
	artist: { label: "작가 표기 통합", views: ["artist"] },
} as const;

type CatalogTool = keyof typeof catalogTools;
type CatalogProps = Pick<
	CurationTabProps,
	"revision" | "onChanged" | "onGroup"
>;

function CatalogToolPanel({
	tool,
	relationKinds,
	...props
}: CatalogProps & {
	tool: CatalogTool;
	relationKinds?: readonly RelationKind[];
}) {
	const { views } = catalogTools[tool];
	const model = useCuration({
		...props,
		active: true,
		initialTab: views[0],
		initialKind: relationKinds?.[0],
	});
	return (
		<CurationPanel model={model} tabs={views} relationKinds={relationKinds} />
	);
}

export default function CurationCatalogTools({
	tools,
	historyKinds,
	...props
}: CatalogProps & {
	tools: readonly CatalogTool[];
	historyKinds?: readonly RelationKind[];
}) {
	const [selected, select] = useState<CatalogTool | null>(null);
	return (
		<>
			<div className="quick-actions">
				{tools.map((tool) => (
					<Button
						key={tool}
						label={catalogTools[tool].label}
						size="sm"
						variant="ghost"
						aria-expanded={selected === tool}
						onClick={() => select(selected === tool ? null : tool)}
					/>
				))}
			</div>
			{selected && (
				<CatalogToolPanel
					key={selected}
					tool={selected}
					relationKinds={selected === "history" ? historyKinds : undefined}
					{...props}
				/>
			)}
		</>
	);
}
