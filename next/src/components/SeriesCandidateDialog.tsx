import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { Dialog, DialogHeader } from "@astryxdesign/core/Dialog";
import { useCallback, useEffect, useRef, useState } from "react";
import {
	approveSeriesCandidate,
	type SeriesCandidates,
	type ShelfGroup,
	seriesCandidateIssues,
	seriesCandidates,
} from "../lib/curation";
import { errorText } from "../lib/library";
import "./series-candidates.css";

export default function SeriesCandidateDialog({
	onClose,
	onRegistered,
}: {
	onClose: () => void;
	onRegistered: (series: ShelfGroup) => void;
}) {
	const [result, setResult] = useState<SeriesCandidates | null>(null);
	const request = useRef(0);
	const [conflicts, setConflicts] = useState(false);
	const [selection, setSelection] = useState("");
	const [registering, setRegistering] = useState(false);
	const [error, setError] = useState("");
	const rescan = useCallback(() => {
		const ticket = ++request.current;
		setError("");
		setResult(null);
		void seriesCandidates()
			.then((value) => {
				if (ticket === request.current) setResult(value);
			})
			.catch((cause) => {
				if (ticket === request.current) setError(errorText(cause));
			});
	}, []);
	useEffect(() => {
		rescan();
		return () => {
			request.current++;
		};
	}, [rescan]);

	const items = result?.items ?? [];
	const visible = items.filter((item) => (item.issue !== null) === conflicts);
	const selected = visible.find(({ id }) => id === selection) ?? visible[0];
	const conflictCount = items.filter(({ issue }) => issue !== null).length;

	async function register() {
		if (!selected || selected.issue || registering) return;
		setRegistering(true);
		setError("");
		try {
			onRegistered(await approveSeriesCandidate(selected.id));
		} catch (cause) {
			setError(errorText(cause));
			setRegistering(false);
		}
	}

	return (
		<Dialog
			isOpen
			width="min(94vw, 940px)"
			maxHeight="90dvh"
			padding={3}
			purpose="form"
			aria-label="시리즈 후보"
			onOpenChange={(open) => {
				if (!open && !registering) onClose();
			}}
		>
			<DialogHeader
				title="시리즈 후보"
				subtitle={
					result
						? `보관 파일 ${result.examined.toLocaleString("ko-KR")}개 확인`
						: undefined
				}
			/>
			{error && <Banner role="alert" status="error" title={error} />}
			{result ? (
				<>
					<fieldset
						className="series-candidate-controls"
						aria-label="후보 구분"
					>
						<Button
							size="sm"
							variant={conflicts ? "ghost" : "secondary"}
							label={`등록 후보 ${items.length - conflictCount}개`}
							aria-pressed={!conflicts}
							isDisabled={registering}
							onClick={() => setConflicts(false)}
						/>
						<Button
							size="sm"
							variant={conflicts ? "secondary" : "ghost"}
							label={`확인 필요 ${conflictCount}개`}
							aria-pressed={conflicts}
							isDisabled={registering}
							onClick={() => setConflicts(true)}
						/>
					</fieldset>
					{selected ? (
						<div className="series-candidate-layout">
							<ul className="series-candidate-directory" aria-label="후보 목록">
								{visible.map((item) => (
									<li key={item.id}>
										<button
											type="button"
											aria-pressed={selected.id === item.id}
											disabled={registering}
											onClick={() => setSelection(item.id)}
										>
											<span>{item.name}</span>
											<span>{item.works.length}개</span>
										</button>
									</li>
								))}
							</ul>
							<section
								className="series-candidate-detail"
								aria-label="선택 후보"
							>
								<h3>{selected.name}</h3>
								{selected.issue && (
									<Banner
										status="warning"
										title={seriesCandidateIssues[selected.issue]}
									/>
								)}
								<div className="series-candidate-works" key={selected.id}>
									<table aria-label="등록 예정 작품 순서">
										<thead>
											<tr>
												<th scope="col">순서</th>
												<th scope="col">작품 제목</th>
												<th scope="col">권·편 표기</th>
											</tr>
										</thead>
										<tbody>
											{selected.works.map((work) => (
												<tr key={work.fileId}>
													<td>{work.position}</td>
													<td>{work.title}</td>
													<td>{work.marker}</td>
												</tr>
											))}
										</tbody>
									</table>
								</div>
							</section>
						</div>
					) : (
						<p role="status">
							{conflicts
								? "확인할 후보가 없습니다."
								: "등록할 후보가 없습니다."}
						</p>
					)}
				</>
			) : (
				!error && <p role="status">작품 제목에서 권·편 표기를 찾고 있습니다…</p>
			)}
			<div className="series-candidate-actions">
				<Button
					label="닫기"
					size="sm"
					variant="ghost"
					isDisabled={registering}
					onClick={onClose}
				/>
				<Button
					label="다시 찾기"
					size="sm"
					variant="secondary"
					isDisabled={registering || (!result && !error)}
					onClick={rescan}
				/>
				<Button
					label="이 시리즈 등록"
					size="sm"
					variant="primary"
					isDisabled={!selected || Boolean(selected.issue) || registering}
					onClick={() => void register()}
				/>
			</div>
		</Dialog>
	);
}
