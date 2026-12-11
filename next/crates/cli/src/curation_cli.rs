use rosemary_core::{Catalog, Library, RelationDecision};
use serde_json::{Value, to_value};
pub fn run(c: Catalog, args: &[String]) -> Result<Value, String> {
    let result=match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice(){
 ["organize","preview",stage]=>to_value(Library::new(c).organize_preview(stage).map_err(|e|e.to_string())?),
 ["organize","apply",id]=>to_value(Library::new(c).organize_apply(id).map_err(|e|e.to_string())?),
 ["organize","resume",id]=>to_value(Library::new(c).organize_resume(id).map_err(|e|e.to_string())?),
 ["shelf-placements",file]=>to_value(apply_creator_placements(&c,file)?),
 ["refresh"]=>to_value(c.refresh_curation().map_err(|e|e.to_string())?),
 ["relations",filter,offset]=>to_value(c.relation_page(filter,offset.parse().map_err(|_|"offset 오류")?).map_err(|e|e.to_string())?),
 ["show",id]=>to_value(c.book_organization(id).map_err(|e|e.to_string())?),
 ["incoming",key]=>to_value(c.incoming_relations(key).map_err(|e|e.to_string())?),
 ["groups",kind,query,offset]=>to_value(c.group_page(kind,query,offset.parse().map_err(|_|"offset 오류")?).map_err(|e|e.to_string())?),
 ["propose",left,right]=>to_value(c.propose_relation(left,right).map_err(|e|e.to_string())?),
 ["compare",left,right]=>to_value(Library::new(c).compare_files(left,right).map_err(|e|e.to_string())?),
 ["decide",id,version,json]=>{let decision:RelationDecision=serde_json::from_str(json).map_err(|e|e.to_string())?;to_value(Library::new(c).decide_relation(id,version.parse().map_err(|_|"version 오류")?,&decision).map_err(|e|e.to_string())?)},
 ["alias",from,to]=>to_value(c.set_artist_alias(from,if *to=="--clear"{None}else{Some(*to)}).map_err(|e|e.to_string())?),
 ["artists",file,json]=>{let names:Option<Vec<String>>=serde_json::from_str(json).map_err(|e|e.to_string())?;to_value(c.set_book_artists(file,names).map_err(|e|e.to_string())?)},
 ["series",id,name]=>to_value(c.save_series(if *id=="--new"{None}else{Some(*id)},name).map_err(|e|e.to_string())?),
 ["series-candidates"]=>to_value(c.series_candidates().map_err(|e|e.to_string())?),
 ["overlap-hint",left,left_stamp,right,right_stamp,evidence]=>to_value(Library::new(c).record_overlap_hint(left,left_stamp,right,right_stamp,evidence).map_err(|e|e.to_string())?),
 ["series-hint",file,stamp,name,position,evidence]=>to_value(Library::new(c).record_series_hint(file,stamp,name,if *position=="--unnumbered"{None}else{Some(position.parse().map_err(|_|"순서 오류")?)},evidence).map_err(|e|e.to_string())?),
 ["series-candidates",id,"--approve"]=>to_value(c.approve_series_candidate(id).map_err(|e|e.to_string())?),
 ["membership",file,series,position]=>to_value(c.assign_series(file,series,if *position=="--remove"{None}else{Some(position.parse().map_err(|_|"순서 오류")?)},*position=="--remove").map_err(|e|e.to_string())?),
 _=>return Err("curation refresh | relations pending/accepted/rejected/all OFFSET | show FILE_ID | incoming SOURCE_KEY | groups artist/series QUERY OFFSET | compare FILE_ID FILE_ID | propose FILE_ID FILE_ID | decide ID VERSION JSON | alias FROM TO/--clear | artists FILE_ID JSON/null | series ID/--new NAME | series-candidates [ID --approve] | membership FILE_ID SERIES_ID ORDER/--remove | shelf-placements FILE | series-hint FILE_ID STAMP NAME ORDER/--unnumbered EVIDENCE | overlap-hint LEFT STAMP RIGHT STAMP EVIDENCE".into())
 };
    result.map_err(|e| e.to_string())
}

fn apply_creator_placements(catalog: &Catalog, file: &str) -> Result<usize, String> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Preferences {
        catalog_id: String,
        placements: Vec<rosemary_core::CreatorPlacement>,
    }
    let source = std::fs::File::open(file).map_err(|e| e.to_string())?;
    let preferences: Preferences =
        serde_json::from_reader(std::io::BufReader::new(source)).map_err(|e| e.to_string())?;
    catalog
        .set_creator_placements(&preferences.catalog_id, &preferences.placements)
        .map_err(|e| e.to_string())
}
