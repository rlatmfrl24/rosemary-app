import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { TextInput } from "@astryxdesign/core/TextInput";
import type { useRetention } from "../app/useRetention";
import { chooseStorage, setStorage } from "../lib/review";
export default function StorageSettingsForm({
	model,
}: {
	model: ReturnType<typeof useRetention>;
}) {
	const {
		draft,
		setDraft,
		setDirty,
		busy,
		error,
		draftDirty,
		run,
		configured,
	} = model;
	return (
		<section className="settings-group storage-settings">
			<h2>보관</h2>
			<TextInput
				label="관리 저장소"
				aria-label="관리 저장소"
				description="선택한 폴더는 즉시 적용됩니다. 경로를 바꾼 뒤에는 승인 전 보관 계획을 다시 확인하세요."
				value={draft}
				isDisabled={busy}
				onChange={(value) => {
					draftDirty.current = true;
					setDirty(true);
					setDraft(value);
				}}
				placeholder="보관할 폴더를 선택하거나 절대 경로 입력"
			/>
			<div className="review-actions">
				<Button
					label="저장소 폴더 선택"
					variant="secondary"
					size="sm"
					isDisabled={busy}
					onClick={() =>
						void run(async () => configured(await chooseStorage()))
					}
				/>
				<Button
					label="저장소 적용"
					variant="primary"
					size="sm"
					isDisabled={busy || !draft.trim()}
					onClick={() =>
						void run(async () => configured(await setStorage(draft)))
					}
				/>
			</div>
			{error && <Banner role="alert" status="error" title={error} />}
		</section>
	);
}
