import CurationCandidateQueue, {
	type CurationTabProps,
} from "./CurationCandidateQueue";
import CurationCatalogTools from "./CurationCatalogTools";

export default function SeriesTab({ onApplied, ...catalog }: CurationTabProps) {
	return (
		<CurationCandidateQueue
			kind="series"
			revision={catalog.revision}
			onApplied={onApplied}
			refreshLabel="시리즈 후보 찾기"
		>
			<CurationCatalogTools
				{...catalog}
				tools={["history", "series"]}
				historyKinds={["sequel"]}
			/>
		</CurationCandidateQueue>
	);
}
