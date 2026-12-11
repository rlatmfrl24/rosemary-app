import { Badge } from "@astryxdesign/core/Badge";
import { Button } from "@astryxdesign/core/Button";
import {
	Table,
	TableBody,
	TableCell,
	TableHeader,
	TableHeaderCell,
	type TablePlugin,
	TableRow,
} from "@astryxdesign/core/Table";
import type { ButtonHTMLAttributes } from "react";
import {
	type CatalogItem,
	collectionLabels,
	stateLabels,
} from "../lib/library";
import { reviewLabels } from "../lib/review";

const tablePlugins: Record<string, TablePlugin<Record<string, unknown>>> = {
	viewport: {
		transformScrollWrapper: (props) => ({
			...props,
			htmlProps: {
				...props.htmlProps,
				className: "book-list book-table-scroll",
				tabIndex: 0,
			},
		}),
	},
};

export default function BookTable({
	items,
	rowProps,
}: {
	items: CatalogItem[];
	rowProps: (
		item: CatalogItem,
		index: number,
	) => ButtonHTMLAttributes<HTMLButtonElement>;
}) {
	return (
		<Table
			className="book-table library-table"
			aria-label="장서 검색 결과"
			density="compact"
			hasHover
			plugins={tablePlugins}
		>
			<TableHeader>
				<TableRow>
					<TableHeaderCell scope="col">작품</TableHeaderCell>
					<TableHeaderCell scope="col" className="book-col-state">
						파일 상태
					</TableHeaderCell>
					<TableHeaderCell scope="col" className="book-col-artist">
						작가
					</TableHeaderCell>
					<TableHeaderCell scope="col" className="book-col-collection">
						보관 구분
					</TableHeaderCell>
					<TableHeaderCell scope="col" className="book-col-review">
						검토 상태
					</TableHeaderCell>
				</TableRow>
			</TableHeader>
			<TableBody>
				{items.map((item, index) => {
					const state = stateLabels[item.fileState] ?? item.fileState;
					return (
						<TableRow key={item.fileId}>
							<TableCell>
								<Button
									{...rowProps(item, index)}
									label={item.title}
									size="sm"
									variant="ghost"
								>
									<span className="book-title" title={item.title}>
										{item.title}
									</span>
								</Button>
							</TableCell>
							<TableCell
								className="book-file-state"
								data-state={item.fileState}
							>
								<Badge
									label={state}
									variant={
										item.fileState === "available" ? "success" : "warning"
									}
								/>
							</TableCell>
							<TableCell>{item.artists.join(", ") || "작가 미상"}</TableCell>
							<TableCell>
								{collectionLabels[item.collection] ?? item.collection}
								{item.retained && (
									<small className="book-retained">유지 예외</small>
								)}
							</TableCell>
							<TableCell className="book-review-state">
								{item.reviewApplied
									? "보관 완료"
									: (reviewLabels[item.reviewDecision] ?? item.reviewDecision)}
							</TableCell>
						</TableRow>
					);
				})}
			</TableBody>
		</Table>
	);
}
