import CurationCandidateQueue, {
	type CurationTabProps,
} from "./CurationCandidateQueue";
import CurationCatalogTools from "./CurationCatalogTools";

export default function MetadataTab({
	onApplied,
	...catalog
}: CurationTabProps) {
	return (
		<CurationCandidateQueue
			kind="metadata"
			revision={catalog.revision}
			onApplied={onApplied}
		>
			<CurationCatalogTools {...catalog} tools={["artist"]} />
		</CurationCandidateQueue>
	);
}
