import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { CheckboxInput } from "@astryxdesign/core/CheckboxInput";
import { TextArea } from "@astryxdesign/core/TextArea";
import { TextInput } from "@astryxdesign/core/TextInput";
import type { useIntake } from "../app/useIntake";

export default function IntakeSettingsForm({
	model,
}: {
	model: ReturnType<typeof useIntake>;
}) {
	const {
		status,
		draft,
		setDraft,
		preferred,
		setPreferred,
		excluded,
		setExcluded,
		busy,
		error,
	} = model;
	const disabled = busy || status === null;
	return (
		<>
			{busy && (
				<p role="status" className="help-text">
					수집 작업을 마치면 설정을 변경할 수 있습니다.
				</p>
			)}
			<fieldset disabled={disabled} aria-label="수집 조건">
				<section className="settings-group">
					<h2>수집 기준</h2>
					<TextInput
						label="마지막 수집 작품 URL"
						description="기준 URL을 바꾸면 미완료 수집은 새 기준으로 다시 시작합니다."
						value={draft.cursorUrl}
						isDisabled={disabled}
						onChange={(cursorUrl) =>
							setDraft((current) => ({ ...current, cursorUrl }))
						}
					/>
					<CheckboxInput
						label="다음 실행부터 자동 수집·전송·출력 대조"
						value={draft.autoStart}
						isDisabled={disabled}
						onChange={(autoStart) =>
							setDraft((current) => ({ ...current, autoStart }))
						}
					/>
				</section>
				<section className="settings-group">
					<h2>태그</h2>
					<p className="help-text">
						한 줄에 태그 하나를 namespace:value 형식으로 입력하세요.
					</p>
					<div className="intake-tag-fields">
						<TextArea
							label="선호 태그"
							value={preferred}
							isDisabled={disabled}
							onChange={setPreferred}
						/>
						<TextArea
							label="비선호 태그"
							value={excluded}
							isDisabled={disabled}
							onChange={setExcluded}
						/>
					</div>
				</section>
				<div className="review-actions settings-footer">
					<Button
						label="수집 조건 저장"
						variant="primary"
						size="sm"
						isDisabled={disabled}
						onClick={() => void model.saveSettings("conditions")}
					/>
				</div>
			</fieldset>
			{error && <Banner role="alert" status="error" title={error} />}
		</>
	);
}
