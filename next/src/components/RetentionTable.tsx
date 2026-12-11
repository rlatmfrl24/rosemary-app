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
import { displayPath, stateLabels } from "../lib/library";
import type { RetentionItem, ReviewRecord } from "../lib/review";

const retentionTablePlugins: Record<
	string,
	TablePlugin<Record<string, unknown>>
> = {
	viewport: {
		transformScrollWrapper: (props) => ({
			...props,
			htmlProps: {
				...props.htmlProps,
				className: "retention-table-scroll",
				tabIndex: 0,
			},
		}),
	},
};

export function RetentionQueueTable({
	candidates,
	excluded,
	busy,
	loading,
	onSelect,
}: {
	candidates: ReviewRecord[];
	excluded: ReadonlySet<string>;
	busy: boolean;
	loading: boolean;
	onSelect: (fileId: string, checked: boolean) => void;
}) {
	return (
		<Table
			className="retention-table retention-selection"
			aria-label="보관 대기 목록"
			density="compact"
			hasHover
			plugins={retentionTablePlugins}
		>
			<colgroup>
				<col className="retention-col-select" />
				<col />
				<col className="retention-col-state" />
			</colgroup>
			<TableHeader>
				<TableRow>
					<TableHeaderCell scope="col">선택</TableHeaderCell>
					<TableHeaderCell scope="col">작품</TableHeaderCell>
					<TableHeaderCell scope="col">파일 상태</TableHeaderCell>
				</TableRow>
			</TableHeader>
			<TableBody>
				{candidates.length === 0 && (
					<TableRow>
						<TableCell className="retention-empty" colSpan={3}>
							{loading
								? "보관 대기 목록을 불러오는 중…"
								: "보관 대기 작품이 없습니다."}
						</TableCell>
					</TableRow>
				)}
				{candidates.map((entry) => (
					<TableRow key={entry.fileId}>
						<TableCell>
							<CheckboxInput
								label={entry.title}
								isLabelHidden
								size="sm"
								value={!excluded.has(entry.fileId)}
								isDisabled={busy}
								onChange={(checked) => onSelect(entry.fileId, checked)}
							/>
						</TableCell>
						<TableHeaderCell scope="row" className="retention-title">
							{entry.title}
						</TableHeaderCell>
						<TableCell className="retention-state" data-state={entry.fileState}>
							{stateLabels[entry.fileState] ?? entry.fileState}
						</TableCell>
					</TableRow>
				))}
			</TableBody>
		</Table>
	);
}

export function RetentionPlanTable({ items }: { items: RetentionItem[] }) {
	return (
		<Table
			className="retention-table retention-items"
			aria-label="보관할 파일과 처리 결과"
			density="compact"
			hasHover
			plugins={retentionTablePlugins}
		>
			<colgroup>
				<col className="retention-col-title" />
				<col />
			</colgroup>
			<TableHeader>
				<TableRow>
					<TableHeaderCell scope="col">작품</TableHeaderCell>
					<TableHeaderCell scope="col">이동 경로</TableHeaderCell>
				</TableRow>
			</TableHeader>
			<TableBody>
				{items.map((item) => (
					<TableRow key={item.id}>
						<TableHeaderCell scope="row" className="retention-title">
							{item.title}
							{item.phase === "done" && (
								<small className="retention-done">보관 완료</small>
							)}
						</TableHeaderCell>
						<TableCell>
							<dl className="retention-paths">
								<div>
									<dt>출발지</dt>
									<dd>{displayPath(item.sourcePath)}</dd>
								</div>
								<div>
									<dt>보관 경로</dt>
									<dd>{displayPath(item.targetPath)}</dd>
								</div>
							</dl>
							{item.error && <p role="alert">{item.error}</p>}
							{item.resolution && <p>{item.resolution}</p>}
						</TableCell>
					</TableRow>
				))}
			</TableBody>
		</Table>
	);
}
