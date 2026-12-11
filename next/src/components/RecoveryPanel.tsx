import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { Card } from "@astryxdesign/core/Card";
import { Collapsible } from "@astryxdesign/core/Collapsible";
import { TextArea } from "@astryxdesign/core/TextArea";
import { TextInput } from "@astryxdesign/core/TextInput";
import { useState } from "react";

function RecoveryFileField({
	fileId,
	busy,
}: {
	fileId: string;
	busy: boolean;
}) {
	const [value, setValue] = useState("");
	return (
		<TextInput
			label="직접 지정할 압축 파일"
			aria-label={`직접 지정 파일 ${fileId}`}
			htmlName="path"
			placeholder="대조한 폴더 안의 압축 파일 절대 경로"
			value={value}
			onChange={setValue}
			isDisabled={busy}
			isRequired
			ref={(input) => {
				// Astryx exposes aria-required. Restore native form validation too.
				if (input) input.required = true;
			}}
		/>
	);
}

import type { useRecovery } from "../app/useRecovery";
import { displayPath } from "../lib/library";
import {
	applyRecovery,
	chooseCandidate,
	chooseRecoveryPath,
	createBackup,
	offerRecoveryFile,
	openCandidate,
	recoverySetup,
} from "../lib/recovery";
export default function RecoveryPanel({
	model,
}: {
	model: ReturnType<typeof useRecovery>;
}) {
	const {
		onApplied,
		backup,
		setBackup,
		roots,
		setRoots,
		recent,
		setRecent,
		page,
		setPage,
		busy,
		error,
		message,
		setMessage,
		rootsDirty,
		result,
		summary,
		applied,
		run,
		load,
		prepare,
	} = model;
	return (
		<section className="recovery-panel">
			<div className="retention-body" aria-busy={busy}>
				<fieldset disabled={busy} aria-label="카탈로그 백업과 복원">
					<section className="settings-group">
						<h2>카탈로그 백업</h2>
						<p className="help-text">
							백업에는 작품 정보와 판단 기록이 들어갑니다. 압축 파일은 별도로
							보관하세요.
						</p>
						<div className="review-actions">
							<Button
								label="현재 카탈로그 백업 만들기"
								variant="secondary"
								size="sm"
								isDisabled={busy}
								onClick={() =>
									void run(async () => {
										const b = await createBackup();
										setBackup(displayPath(b.path));
										setMessage(
											`${b.files.toLocaleString()}개 파일의 카탈로그 백업을 만들었습니다: ${displayPath(b.path)}`,
										);
									})
								}
							/>
						</div>
					</section>
					<section className="settings-group">
						<h2>파일 대조·복원</h2>
						<TextInput
							label="복원할 백업"
							aria-label="복원할 백업"
							value={backup}
							isDisabled={busy}
							onChange={setBackup}
							placeholder="카탈로그 백업의 절대 경로"
						/>
						<TextArea
							label="현재 파일 폴더"
							description="한 줄에 하나"
							aria-label="현재 파일 폴더"
							rows={3}
							value={roots}
							isDisabled={busy}
							onChange={(value) => {
								rootsDirty.current = true;
								setRoots(value);
							}}
							placeholder="현재 장서와 관리 저장소의 절대 경로"
						/>
						<div className="review-actions">
							<Button
								label="백업 파일 선택"
								variant="secondary"
								size="sm"
								isDisabled={busy}
								onClick={() =>
									void run(async () => {
										const p = await chooseRecoveryPath("backup");
										if (p) setBackup(displayPath(p));
									})
								}
							/>
							<Button
								label="대조할 폴더 추가"
								variant="secondary"
								size="sm"
								isDisabled={busy}
								onClick={() =>
									void run(async () => {
										const p = await chooseRecoveryPath("folder");
										if (p) {
											rootsDirty.current = true;
											setRoots((s) =>
												[s, displayPath(p)].filter(Boolean).join("\n"),
											);
										}
									})
								}
							/>
							<Button
								label="백업과 파일 대조"
								variant="primary"
								size="sm"
								isDisabled={busy || !backup.trim() || !roots.trim()}
								onClick={() => void run(() => prepare(false))}
							/>
							<Button
								label="현재 카탈로그 파일 다시 대조"
								variant="secondary"
								size="sm"
								isDisabled={busy || !roots.trim()}
								onClick={() => void run(() => prepare(true))}
							/>
						</div>
					</section>
				</fieldset>
				{busy && (
					<Banner role="status" status="info" title="백업·복원 작업 처리 중" />
				)}
				{error && <Banner role="alert" status="error" title={error} />}
				{message && <Banner role="status" status="success" title={message} />}
				{page && summary && (
					<section
						className="recovery-result"
						data-state={summary.state}
						aria-label="파일 대조와 복원 결과"
						tabIndex={-1}
						ref={result}
					>
						<h2>
							{applied ? "복원·파일 연결 적용 완료" : "복원 승인 전 파일 대조"}
						</h2>
						<p>
							전체 {summary.total.toLocaleString()}개 · 기존 경로 일치{" "}
							{summary.unchanged.toLocaleString()}개 · 내용 확인{" "}
							{summary.verified}개 · 직접 확인 필요 {summary.needsConfirmation}
							개 · 찾지 못함 {summary.missing}개
						</p>
						<p>
							연결할 파일 {summary.selected.toLocaleString()}개. 미연결 파일은
							열기 전에 다시 연결해야 합니다.
						</p>
						<p>
							판단 기록: 현재 {summary.currentReviews}개 → 백업{" "}
							{summary.backupReviews}개. 승인하면 작품 정보와 판단 기록이 백업
							시점으로 돌아갑니다.
						</p>
						<p>백업: {displayPath(summary.backupPath)}</p>
						{summary.scanIssues.length > 0 && (
							<Collapsible
								trigger={`대조에서 제외된 경로 ${summary.scanIssues.length}개`}
								defaultIsOpen={false}
							>
								<ul>
									{summary.scanIssues.map((issue) => (
										<li key={issue}>{issue}</li>
									))}
								</ul>
							</Collapsible>
						)}
						<ul className="recovery-items">
							{page.items.map((item) => (
								<li key={item.fileId} data-file-id={item.fileId}>
									<strong>{item.title}</strong>
									<p>이전: {displayPath(item.oldPath)}</p>
									{item.candidates.length === 0 && <p>후보 없음</p>}
									{!applied && (
										<form
											key={`${summary.id}:${item.fileId}`}
											className="recovery-manual"
											onSubmit={(e) => {
												e.preventDefault();
												const path = String(
													new FormData(e.currentTarget).get("path") ?? "",
												).trim();
												void run(async () => {
													await offerRecoveryFile(
														summary.id,
														item.fileId,
														path,
													);
													await load(summary.id, page.offset);
												});
											}}
										>
											<RecoveryFileField fileId={item.fileId} busy={busy} />
											<div className="review-actions">
												<Button
													type="submit"
													label="직접 지정 파일 대조"
													variant="secondary"
													size="sm"
													isDisabled={busy}
												/>
												<Button
													label="연결할 파일 찾아보기"
													variant="secondary"
													size="sm"
													isDisabled={busy}
													onClick={() =>
														void run(async () => {
															const path = await chooseRecoveryPath("archive");
															if (path) {
																await offerRecoveryFile(
																	summary.id,
																	item.fileId,
																	path,
																);
																await load(summary.id, page.offset);
															}
														})
													}
												/>
											</div>
										</form>
									)}
									{item.candidates.map((candidate) => (
										<Card className="recovery-candidate" key={candidate.id}>
											<p>{displayPath(candidate.path)}</p>
											<p>{candidate.evidence}</p>
											<div className="review-actions">
												<Button
													label="후보 반디뷰로 확인"
													variant="secondary"
													size="sm"
													isDisabled={busy}
													onClick={() =>
														void run(async () => {
															await openCandidate(
																summary.id,
																item.fileId,
																candidate.id,
															);
															setMessage("반디뷰에 열기를 요청했습니다.");
														})
													}
												/>
												<Button
													label={
														item.selected === candidate.id
															? "연결 선택됨"
															: "이 파일을 확인하고 연결 선택"
													}
													variant="secondary"
													size="sm"
													isDisabled={busy || applied}
													aria-pressed={item.selected === candidate.id}
													onClick={() =>
														void run(async () => {
															await chooseCandidate(
																summary.id,
																item.fileId,
																candidate.id,
															);
															await load(summary.id, page.offset);
														})
													}
												/>
											</div>
										</Card>
									))}
									{item.selected && !applied && (
										<Button
											label="연결 선택 해제"
											variant="ghost"
											size="sm"
											isDisabled={busy}
											onClick={() =>
												void run(async () => {
													await chooseCandidate(summary.id, item.fileId, null);
													await load(summary.id, page.offset);
												})
											}
										/>
									)}
								</li>
							))}
						</ul>
						<div className="review-actions">
							<Button
								label="대조 이전 페이지"
								variant="secondary"
								size="sm"
								isDisabled={busy || page.offset === 0}
								onClick={() =>
									void run(() =>
										load(summary.id, Math.max(0, page.offset - 50)),
									)
								}
							/>
							<span>
								{page.total === 0
									? "변경할 파일 없음"
									: `${page.offset + 1}–${Math.min(page.offset + 50, page.total)} / ${page.total}`}
							</span>
							<Button
								label="대조 다음 페이지"
								variant="secondary"
								size="sm"
								isDisabled={busy || page.offset + 50 >= page.total}
								onClick={() =>
									void run(() => load(summary.id, page.offset + 50))
								}
							/>
							{!applied && (
								<Button
									label="선택한 연결로 복원 승인"
									variant="primary"
									isDisabled={busy}
									onClick={() =>
										void run(async () => {
											await applyRecovery(summary.id);
											await load(summary.id, page.offset);
											setRecent((await recoverySetup()).recent);
											await onApplied();
											setMessage(
												"복원을 완료했습니다. 파일 연결과 설정을 갱신했습니다.",
											);
										})
									}
								/>
							)}
							<Button
								label="대조 닫기"
								variant="ghost"
								isDisabled={busy}
								onClick={() => setPage(null)}
							/>
						</div>
					</section>
				)}
				{recent.length > 0 && (
					<Collapsible trigger="최근 파일 대조·복원" defaultIsOpen={false}>
						<ul>
							{recent.map((s) => (
								<li key={s.id}>
									<Button
										label={`${s.state === "applied" ? "적용 결과" : "미적용 대조 이어서 확인"} · ${s.total.toLocaleString()}개 · ${displayPath(s.backupPath)}`}
										variant="ghost"
										size="sm"
										isDisabled={busy}
										onClick={() => void run(() => load(s.id))}
									/>
								</li>
							))}
						</ul>
					</Collapsible>
				)}
			</div>
		</section>
	);
}
