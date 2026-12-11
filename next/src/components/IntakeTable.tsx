import { Badge, type BadgeVariant } from "@astryxdesign/core/Badge";
import type { DropdownMenuOption } from "@astryxdesign/core/DropdownMenu";
import { Link } from "@astryxdesign/core/Link";
import { MoreMenu } from "@astryxdesign/core/MoreMenu";
import { ProgressBar } from "@astryxdesign/core/ProgressBar";
import {
	Table,
	TableBody,
	TableCell,
	TableHeader,
	TableHeaderCell,
	type TablePlugin,
	TableRow,
} from "@astryxdesign/core/Table";
import type { IntakeItem } from "../lib/intake";

const labels: Record<string, string> = {
	pending: "전송 대기",
	excluded: "태그 제외",
	existing: "기존 장서",
	conflict: "확인 필요",
	submitting: "접수 확인 중",
	unknown: "접수 불명 · 재전송 보류",
	sent: "접수됨",
	downloading: "다운로드 중",
	engine_failed: "다운로드 오류",
	output_needed: "압축 파일 확인 필요",
	ready: "다운로드 완료",
};
const variants: Record<string, BadgeVariant> = {
	ready: "success",
	conflict: "warning",
	unknown: "warning",
	output_needed: "warning",
	engine_failed: "error",
};
const connectable = new Set([
	"unknown",
	"sent",
	"downloading",
	"engine_failed",
	"output_needed",
	"submitting",
]);
const plugins: Record<string, TablePlugin<Record<string, unknown>>> = {
	viewport: {
		transformScrollWrapper: (props) => ({
			...props,
			htmlProps: {
				...props.htmlProps,
				className: "intake-table-scroll",
				tabIndex: 0,
			},
		}),
	},
};

export default function IntakeTable({
	items,
	offset,
	busy,
	emptyMessage,
	onDispatch,
	onConnect,
	onRelations,
	onDismiss,
}: {
	items: IntakeItem[];
	offset: number;
	busy: boolean;
	emptyMessage: string;
	onDispatch: (sourceKey: string) => void;
	onConnect: (sourceKey: string) => void;
	onRelations: (item: IntakeItem) => void;
	onDismiss: (item: IntakeItem) => void;
}) {
	return (
		<Table
			aria-label="수집 작품 목록"
			className="intake-table"
			density="compact"
			hasHover
			plugins={plugins}
		>
			<TableHeader>
				<TableRow isHeaderRow>
					<TableHeaderCell scope="col" className="intake-col-number">
						번호
					</TableHeaderCell>
					<TableHeaderCell scope="col">작품</TableHeaderCell>
					<TableHeaderCell scope="col" className="intake-col-state">
						상태
					</TableHeaderCell>
					<TableHeaderCell scope="col" className="intake-col-reason">
						처리 사유
					</TableHeaderCell>
					<TableHeaderCell scope="col" className="intake-col-actions">
						작업
					</TableHeaderCell>
				</TableRow>
			</TableHeader>
			<TableBody>
				{items.length === 0 && (
					<TableRow>
						<TableCell colSpan={5} className="intake-empty">
							{emptyMessage}
						</TableCell>
					</TableRow>
				)}
				{items.map((item, index) => {
					const percent = item.downloadPercent;
					const showProgress =
						percent !== null ||
						item.state === "downloading" ||
						item.state === "sent";
					const actions: DropdownMenuOption[] = [];
					if (item.state === "pending") {
						actions.push({
							label: "전송",
							onClick: () => onDispatch(item.sourceKey),
						});
					}
					if (connectable.has(item.state)) {
						actions.push({
							label: "파일 연결",
							onClick: () => onConnect(item.sourceKey),
						});
					}
					actions.push(
						{ label: "관계 확인", onClick: () => onRelations(item) },
						{ type: "divider" },
						{
							label: "목록에서 삭제",
							variant: "destructive",
							onClick: () => onDismiss(item),
						},
					);
					return (
						<TableRow
							key={item.sourceKey}
							data-source-key={item.sourceKey}
							data-state={item.state}
						>
							<TableCell className="intake-number">
								{offset + index + 1}
							</TableCell>
							<TableCell>
								<Link
									className="intake-title"
									href={item.url}
									tooltip={item.title}
									target="_blank"
									color="primary"
									type="inherit"
									weight="semibold"
									display="block"
									maxLines={2}
								>
									{item.title}
								</Link>
								<div className="intake-title-meta">
									<span>{item.gid}</span>
									{item.priority > 0 && (
										<Badge label={`선호 ${item.priority}`} variant="info" />
									)}
								</div>
							</TableCell>
							<TableCell>
								<Badge
									label={
										item.state === "downloading" && percent === 100
											? "다운로드 마무리 중"
											: item.state === "excluded" && item.fileId
												? "제외"
												: labels[item.state]
									}
									variant={variants[item.state] ?? "neutral"}
									className="intake-state"
								/>
								{showProgress && (
									<div className="mt-1.5">
										<ProgressBar
											label={`${item.title} 다운로드 진행률${percent === null ? " 확인 중" : ""}`}
											isLabelHidden
											isIndeterminate={percent === null}
											hasValueLabel
											value={percent ?? undefined}
											variant={item.state === "ready" ? "success" : "accent"}
										/>
										{percent === null && (
											<span className="help-text" aria-hidden="true">
												진행률 확인 중
											</span>
										)}
									</div>
								)}
							</TableCell>
							<TableCell className="intake-reason">
								{item.reason || "—"}
							</TableCell>
							<TableCell className="intake-col-actions">
								<MoreMenu
									items={actions}
									label={`${item.title} 작업 더보기`}
									size="sm"
									isDisabled={busy}
									alignment="end"
									presentation="popover"
								/>
							</TableCell>
						</TableRow>
					);
				})}
			</TableBody>
		</Table>
	);
}
