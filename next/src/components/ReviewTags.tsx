import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import {
	DropdownMenu,
	DropdownMenuRadioGroup,
	DropdownMenuRadioItem,
} from "@astryxdesign/core/DropdownMenu";
import { Icon } from "@astryxdesign/core/Icon";
import { Token } from "@astryxdesign/core/Token";
import { useMemo, useRef, useState } from "react";
import type { IntakeSettings } from "../lib/intake";
import { errorText } from "../lib/library";
import { reviewTagKey, type TagPreference } from "../lib/review-tags";
import "./review-tags.css";

const choices = ["preferred", "neutral", "excluded"] as const;

const preferenceOptions = {
	preferred: { label: "선호", color: "green" },
	neutral: { label: "미선택", color: "default" },
	excluded: { label: "비선호", color: "red" },
} as const;

export default function ReviewTags({
	tags,
	settings,
	onUpdate,
	disabled,
	preview,
}: {
	tags: string[];
	settings: IntakeSettings | null;
	onUpdate: (tag: string, preference: TagPreference) => Promise<void>;
	disabled: boolean;
	preview?: { limit: number; tabIndex: number; onMore: () => void };
}) {
	const pending = useRef(false);
	const [saving, setSaving] = useState(false);
	const [error, setError] = useState("");
	const unavailable = disabled || saving || settings === null;
	const compact = Boolean(preview);
	const chips = useMemo(() => {
		const preferred = new Set(settings?.preferred);
		const excluded = new Set(settings?.excluded);
		const order = compact
			? { preferred: 0, excluded: 1, neutral: 2 }
			: { preferred: 0, neutral: 1, excluded: 2 };
		return tags
			.map((tag) => {
				const key = reviewTagKey(tag);
				const preference: TagPreference = excluded.has(key)
					? "excluded"
					: preferred.has(key)
						? "preferred"
						: "neutral";
				return { tag, preference };
			})
			.sort((a, b) => order[a.preference] - order[b.preference]);
	}, [settings, tags, compact]);
	const shown = preview ? chips.slice(0, preview.limit) : chips;

	async function update(tag: string, preference: TagPreference) {
		if (pending.current || unavailable) return;
		pending.current = true;
		setSaving(true);
		setError("");
		try {
			await onUpdate(tag, preference);
		} catch (e) {
			setError(errorText(e));
		} finally {
			pending.current = false;
			setSaving(false);
		}
	}

	if (!tags.length) return null;
	return (
		<section
			className="review-tag-section"
			aria-label={preview ? "작품 태그" : "태그 선호 설정"}
			aria-busy={saving}
		>
			{!preview && <h3>태그</h3>}
			<div className="tag-list review-tag-list">
				{shown.map(({ tag, preference }) => (
					<DropdownMenu
						key={tag}
						aria-label={`${tag} 태그 선호 설정`}
						menuWidth={144}
						renderTrigger={(trigger) => (
							<button
								{...trigger}
								type="button"
								className="review-tag-trigger"
								aria-disabled={unavailable || undefined}
								aria-label={tag}
								aria-description={preferenceOptions[preference].label}
								data-preference={preference}
								tabIndex={preview?.tabIndex}
								title={`${tag} · ${preferenceOptions[preference].label}`}
							>
								<Token
									className="review-tag-token"
									label={tag}
									color={preferenceOptions[preference].color}
									icon={
										preference !== "neutral" && (
											<Icon
												icon={preference === "preferred" ? "check" : "close"}
												size="xsm"
												color="inherit"
											/>
										)
									}
									endContent={
										<Icon icon="chevronDown" size="xsm" color="inherit" />
									}
								/>
							</button>
						)}
					>
						<DropdownMenuRadioGroup
							label="태그 선호"
							value={preference}
							onChange={(next) => {
								const choice = choices.find((value) => value === next);
								if (choice) void update(tag, choice);
							}}
						>
							{choices.map((value) => (
								<DropdownMenuRadioItem
									key={value}
									value={value}
									label={preferenceOptions[value].label}
									isDisabled={unavailable}
								/>
							))}
						</DropdownMenuRadioGroup>
					</DropdownMenu>
				))}
				{preview && chips.length > shown.length && (
					<Button
						label={`+${chips.length - shown.length}`}
						aria-label={`태그 ${chips.length}개 모두 보기`}
						variant="ghost"
						size="sm"
						tabIndex={preview.tabIndex}
						onClick={preview.onMore}
					/>
				)}
			</div>
			{error && <Banner role="alert" status="error" title={error} />}
		</section>
	);
}
