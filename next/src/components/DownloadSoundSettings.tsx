import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { Selector } from "@astryxdesign/core/Selector";
import { Slider } from "@astryxdesign/core/Slider";
import { Switch } from "@astryxdesign/core/Switch";
import { useEffect, useRef, useState } from "react";
import {
	type DownloadSoundOptions,
	downloadSoundEnabled,
	downloadSoundOptions,
	previewDownloadSound,
	setDownloadSoundEnabled,
	setDownloadSoundOptions,
} from "../lib/intake";
import { errorText } from "../lib/library";

const soundChoices = [
	{ value: "system", label: "Windows 기본음" },
	{ value: "bell", label: "종소리" },
	{ value: "chime", label: "두 음 차임" },
] satisfies { value: DownloadSoundOptions["sound"]; label: string }[];

export default function DownloadSoundSettings() {
	const [enabled, setEnabled] = useState<boolean | null>(null);
	const [options, setOptions] = useState<DownloadSoundOptions | null>(null);
	const [volumeDraft, setVolumeDraft] = useState<number | null>(null);
	const [saving, setSaving] = useState(false);
	const pending = useRef(false);
	const [error, setError] = useState("");
	const preview = options && {
		...options,
		volume: volumeDraft ?? options.volume,
	};

	useEffect(() => {
		let current = true;
		void Promise.all([downloadSoundEnabled(), downloadSoundOptions()])
			.then(([enabled, options]) => {
				if (current) {
					setEnabled(enabled);
					setOptions(options);
				}
			})
			.catch((error) => {
				if (current) setError(errorText(error));
			});
		return () => {
			current = false;
		};
	}, []);

	async function saveOptions(next: DownloadSoundOptions) {
		if (!options || pending.current) return;
		setVolumeDraft(null);
		if (options.sound === next.sound && options.volume === next.volume) return;
		pending.current = true;
		setSaving(true);
		setOptions(next);
		setError("");
		try {
			setOptions(await setDownloadSoundOptions(next));
		} catch (error) {
			setOptions(options);
			setError(errorText(error));
		} finally {
			pending.current = false;
			setSaving(false);
		}
	}

	return (
		<section className="settings-group">
			<h2>다운로드 알림</h2>
			<Switch
				label="다운로드 완료 알림음"
				description="다운로드 목록의 모든 작품이 신작 검토에 등록되면 한 번 울립니다."
				value={enabled ?? false}
				isDisabled={enabled === null}
				changeAction={async (checked) => {
					setError("");
					try {
						setEnabled(await setDownloadSoundEnabled(checked));
					} catch (error) {
						setError(errorText(error));
					}
				}}
			/>
			<div className="download-sound-fields">
				<Selector
					id="download-sound-select"
					label="알림음 종류"
					options={soundChoices}
					value={options?.sound ?? "system"}
					isDisabled={options === null || saving}
					onChange={(value) => {
						const selected = soundChoices.find(
							(choice) => choice.value === value,
						);
						if (preview && selected)
							void saveOptions({ ...preview, sound: selected.value });
					}}
				/>
				<Slider
					label="알림음 볼륨"
					value={preview?.volume ?? 100}
					valueDisplay="text"
					formatValue={(value) => `${value}%`}
					isDisabled={options === null || saving}
					onChange={setVolumeDraft}
					onChangeEnd={(volume: number) => {
						if (options) void saveOptions({ ...options, volume });
					}}
				/>
			</div>
			<div className="review-actions">
				<Button
					label="알림음 미리 듣기"
					variant="secondary"
					size="sm"
					isDisabled={preview === null}
					clickAction={async () => {
						if (!preview) return;
						setError("");
						try {
							await previewDownloadSound(preview);
						} catch (error) {
							setError(errorText(error));
						}
					}}
				/>
			</div>
			{error && <Banner role="alert" status="error" title={error} />}
		</section>
	);
}
