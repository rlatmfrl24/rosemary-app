import { Banner } from "@astryxdesign/core/Banner";
import { Card } from "@astryxdesign/core/Card";
import { useEffect, useState } from "react";
import { type Incoming, incoming, relationLabels } from "../lib/curation";
import { errorText } from "../lib/library";
export default function IncomingRelations({
	sourceKey,
}: {
	sourceKey: string;
}) {
	const [items, setItems] = useState<Incoming[] | null>(null);
	const [error, setError] = useState("");
	useEffect(() => {
		let current = true;
		void incoming(sourceKey).then(
			(result) => {
				if (current) setItems(result);
			},
			(err) => {
				if (current) setError(errorText(err));
			},
		);
		return () => {
			current = false;
		};
	}, [sourceKey]);
	return (
		<div className="incoming-relations">
			{items === null && !error && <p role="status">관계 후보 확인 중…</p>}
			{items?.length === 0 && (
				<p>현재 메타데이터에서 관련 후보를 찾지 못했습니다.</p>
			)}
			{items?.map((r) => (
				<Card key={r.related.editionId} padding={2}>
					<strong>
						{relationLabels[r.kind]} 후보 · {r.related.title}
					</strong>
					<p>{r.reason}</p>
					<small>
						다운로드 전 정보입니다. 파일 등록 후 작품 관계에서
						확인·승인해주세요.
					</small>
				</Card>
			))}
			{error && <Banner role="alert" status="error" title={error} />}
		</div>
	);
}
