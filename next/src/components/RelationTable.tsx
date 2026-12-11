import { Button } from "@astryxdesign/core/Button";
import { CheckboxInput } from "@astryxdesign/core/CheckboxInput";
import {
	Table,
	TableBody,
	TableCell,
	TableHeader,
	TableHeaderCell,
	type TablePlugin,
	TableRow,
} from "@astryxdesign/core/Table";
import { type Relation, relationLabels } from "../lib/curation";

const relationTablePlugins: Record<
	string,
	TablePlugin<Record<string, unknown>>
> = {
	viewport: {
		transformScrollWrapper: (props) => ({
			...props,
			htmlProps: {
				...props.htmlProps,
				className: "curation-table-scroll",
				tabIndex: 0,
			},
		}),
	},
};

export default function RelationTable({
	items,
	selected,
	focusedId,
	bulk,
	disabled,
	onFocus,
	onSelect,
}: {
	items: Relation[];
	selected: string[];
	focusedId: string;
	bulk: boolean;
	disabled: boolean;
	onFocus: (id: string) => void;
	onSelect: (id: string, checked: boolean) => void;
}) {
	return (
		<Table
			className="curation-table"
			aria-label="관계 후보 목록"
			density="compact"
			hasHover
			plugins={relationTablePlugins}
		>
			<colgroup>
				{bulk && <col className="curation-select-col" />}
				<col />
				<col />
				<col className="curation-kind-col" />
				<col className="curation-evidence-col" />
			</colgroup>
			<TableHeader>
				<TableRow>
					{bulk && <TableHeaderCell scope="col">선택</TableHeaderCell>}
					<TableHeaderCell scope="col">기준 작품</TableHeaderCell>
					<TableHeaderCell scope="col">비교 작품</TableHeaderCell>
					<TableHeaderCell scope="col">관계</TableHeaderCell>
					<TableHeaderCell scope="col">근거</TableHeaderCell>
				</TableRow>
			</TableHeader>
			<TableBody>
				{items.map((r) => (
					<TableRow
						key={r.id}
						data-relation-row={r.id}
						data-selected={r.id === focusedId}
					>
						{bulk && (
							<TableCell>
								<CheckboxInput
									label={`${r.left.title} · ${r.right.title} 일괄 승인 선택`}
									isLabelHidden
									size="sm"
									value={selected.includes(r.id)}
									isDisabled={
										disabled ||
										r.state !== "pending" ||
										r.stale ||
										r.confidence === "hint" ||
										r.suggestedKind === "sequel"
									}
									onChange={(checked) => onSelect(r.id, checked)}
								/>
							</TableCell>
						)}
						<TableCell>
							<Button
								label={r.left.title}
								className="curation-row-title"
								id={`relation-${r.id}`}
								size="sm"
								variant="ghost"
								aria-pressed={r.id === focusedId}
								isDisabled={disabled}
								onClick={() => onFocus(r.id)}
								tooltip={r.left.title}
							/>
						</TableCell>
						<TableCell>{r.right.title}</TableCell>
						<TableCell>
							{relationLabels[r.chosenKind ?? r.suggestedKind]}
						</TableCell>
						<TableCell className="curation-evidence">
							{r.stale
								? "재확인 필요"
								: r.confidence === "content"
									? "내용 확인"
									: r.confidence === "source"
										? "원천 개정 정보"
										: "직접 확인 필요"}
						</TableCell>
					</TableRow>
				))}
			</TableBody>
		</Table>
	);
}
