use rosemary_core::{
    Catalog, CatalogQuery, Library, ReadingQueueQuery, ReviewDecision, data_directory,
};
mod curation_cli;
mod intake_cli;
mod personal_cli;
use serde_json::{Value, to_value};
use std::{env, path::PathBuf, process::ExitCode};

fn take_flag(args: &mut Vec<String>, name: &str) -> Result<Option<String>, String> {
    let Some(index) = args.iter().position(|s| s == name) else {
        return Ok(None);
    };
    if index + 1 >= args.len() {
        return Err(format!("{name} 값이 필요합니다."));
    }
    let value = args.remove(index + 1);
    args.remove(index);
    if args.iter().any(|s| s == name) {
        return Err(format!("중복된 옵션: {name}"));
    }
    Ok(Some(value))
}
enum Request {
    Personal(personal_cli::Request),
    Intake(Vec<String>),
    Curation(Vec<String>),
    Status,
    Reading(ReadingQueueQuery),
    List(CatalogQuery),
    Show(String),
    Open(String),
    Preview(PathBuf),
    Apply(String),
    ImportStatus(String),
    PreferencePreview(PathBuf),
    PreferenceApply(String, bool),
    Review(String, ReviewDecision),
    Reviews,
    Storage(Option<PathBuf>),
    RetentionPreview(Vec<String>),
    RetentionApply(String),
    RetentionStatus(String),
    Backup,
    RecoveryPreview(PathBuf, Vec<PathBuf>),
    RecoveryPage(String, u32),
    RecoveryChoose(String, String, Option<String>),
    RecoveryFile(String, String, PathBuf),
    RecoveryOpen(String, String, String),
    RecoveryApply(String),
    RecoveryRecent,
}
fn parse(args: &mut Vec<String>) -> Result<Request, String> {
    if args.first().is_some_and(|s| s == "personal") {
        return personal_cli::parse(&args[1..]).map(Request::Personal);
    }

    if args.first().is_some_and(|s| s == "reading") {
        args.remove(0);
        let q = ReadingQueueQuery {
            text: take_flag(args, "--query")?.unwrap_or_default(),
            order: take_flag(args, "--order")?.unwrap_or_else(|| "personalized".into()),
            offset: take_flag(args, "--offset")?
                .map(|s| {
                    s.parse::<u32>()
                        .map_err(|_| "offset은 0 이상의 정수입니다.")
                })
                .transpose()?
                .unwrap_or(0),
            limit: take_flag(args, "--limit")?
                .map(|s| s.parse::<u16>().map_err(|_| "limit은 정수입니다."))
                .transpose()?
                .unwrap_or(50),
            ..Default::default()
        };
        if !args.is_empty()
            || q.limit == 0
            || q.limit > 200
            || q.text.chars().count() > 512
            || !matches!(q.order.as_str(), "personalized" | "registered")
        {
            return Err(
                "reading [--query TEXT --order personalized/registered --offset N --limit 1..200]"
                    .into(),
            );
        }
        return Ok(Request::Reading(q));
    }

    if args.first().is_some_and(|s| s == "curation") {
        return Ok(Request::Curation(args[1..].to_vec()));
    }
    if args.first().is_some_and(|s| s == "intake") {
        return Ok(Request::Intake(args[1..].to_vec()));
    }
    if args.first().is_some_and(|s| s == "recovery")
        && args
            .get(1)
            .is_some_and(|s| ["list", "status"].contains(&s.as_str()))
    {
        let offset = take_flag(args, "--offset")?
            .map(|s| {
                s.parse::<u32>()
                    .map_err(|_| "offset은 0 이상의 정수여야 합니다.".to_string())
            })
            .transpose()?
            .unwrap_or(0);
        if args.len() != 3 {
            return Err("recovery list/status ID [--offset N]".into());
        }
        return Ok(Request::RecoveryPage(args[2].clone(), offset));
    }
    if args.first().is_some_and(|s| s == "list") {
        args.remove(0);
        let favorites_only = if let Some(i) = args.iter().position(|s| s == "--favorites") {
            args.remove(i);
            true
        } else {
            false
        };
        let mut q = CatalogQuery {
            favorites_only,
            artist: take_flag(args, "--artist")?,
            series: take_flag(args, "--series")?,
            ..Default::default()
        };
        if let Some(s) = take_flag(args, "--query")? {
            q.text = s;
        }
        if let Some(s) = take_flag(args, "--collection")? {
            q.collection = s;
        }
        if let Some(s) = take_flag(args, "--review")? {
            q.review = s;
        }
        if let Some(s) = take_flag(args, "--offset")? {
            q.offset = s
                .parse()
                .map_err(|_| "offset은 0 이상의 정수여야 합니다.")?;
        }
        if let Some(s) = take_flag(args, "--limit")? {
            q.limit = s.parse().map_err(|_| "limit은 정수여야 합니다.")?;
        }
        if !args.is_empty()
            || q.limit == 0
            || q.limit > 200
            || q.text.chars().count() > 512
            || !["all", "unreviewed", "keep", "discard", "applied"].contains(&q.review.as_str())
            || ![
                "all",
                "new",
                "store",
                "favorite",
                "favorite-artist",
                "inactive",
            ]
            .contains(&q.collection.as_str())
        {
            return Err("목록 검색 옵션이 올바르지 않습니다.".into());
        }
        return Ok(Request::List(q));
    }
    match args.as_slice() {
  [a] if a=="backup"=>Ok(Request::Backup),
  [a,b] if a=="recovery"&&b=="recent"=>Ok(Request::RecoveryRecent),
  [a,b,path,roots @ ..] if a=="recovery"&&b=="preview"&& !roots.is_empty()&&roots.len()<=16=>Ok(Request::RecoveryPreview(path.into(),roots.iter().map(PathBuf::from).collect())),
  [a,b,id,file,candidate] if a=="recovery"&&b=="choose"=>Ok(Request::RecoveryChoose(id.clone(),file.clone(),if candidate=="--clear"{None}else{Some(candidate.clone())})),
  [a,b,id,file,path] if a=="recovery"&&b=="file"=>Ok(Request::RecoveryFile(id.clone(),file.clone(),path.into())),
  [a,b,id,file,candidate] if a=="recovery"&&b=="open"=>Ok(Request::RecoveryOpen(id.clone(),file.clone(),candidate.clone())),
  [a,b,id,flag] if a=="recovery"&&b=="apply"&&flag=="--approve"=>Ok(Request::RecoveryApply(id.clone())),
  [a] if a=="reviews"=>Ok(Request::Reviews),
  [a] if a=="storage"=>Ok(Request::Storage(None)),
  [a,path] if a=="storage"=>Ok(Request::Storage(Some(path.into()))),
  [a,id,decision] if a=="review"=>Ok(Request::Review(id.clone(),match decision.as_str(){"keep"=>ReviewDecision::Keep,"discard"=>ReviewDecision::Discard,"clear"=>ReviewDecision::Clear,_=>return Err("판단은 keep/discard/clear입니다. discard는 삭제하지 않습니다.".into())})),
  [a,b,id,flag] if a=="retention"&&b=="apply"&&flag=="--approve"=>Ok(Request::RetentionApply(id.clone())),
  [a,b,id] if a=="retention"&&b=="status"=>Ok(Request::RetentionStatus(id.clone())),
  [a,b,ids @ ..] if a=="retention"&&b=="preview"&& !ids.is_empty() && ids.len()<=200=>Ok(Request::RetentionPreview(ids.to_vec())),
  [a] if a=="status"=>Ok(Request::Status),
  [a,id] if a=="show"=>Ok(Request::Show(id.clone())),
  [a,id] if a=="open"=>Ok(Request::Open(id.clone())),
  [a,b,profile] if a=="import-legacy"&&b=="preferences-preview"=>Ok(Request::PreferencePreview(profile.into())),
  [a,b,id] if a=="import-legacy"&&b=="preferences-apply"=>Ok(Request::PreferenceApply(id.clone(),false)),
  [a,b,id,flag] if a=="import-legacy"&&b=="preferences-apply"&&flag=="--replace-storage"=>Ok(Request::PreferenceApply(id.clone(),true)),
  [a,b,value] if a=="import-legacy"=>match b.as_str(){"preview"=>Ok(Request::Preview(value.into())),"apply"=>Ok(Request::Apply(value.clone())),"status"=>Ok(Request::ImportStatus(value.clone())),_=>Err("가져오기 명령은 preview/apply/status입니다.".into())},
  _=>Err("사용법: rosemary status | reading [--query TEXT --order personalized/registered --offset N --limit N] | list [--review all/unreviewed/keep/discard/applied] | show ID | open ID | import-legacy preview PROFILE / apply ID / status ID / preferences-preview PROFILE / preferences-apply ID [--replace-storage] | review FILE_ID keep/discard/clear | reviews | storage [PATH] | retention preview FILE_ID... / apply PLAN_ID --approve / status PLAN_ID | backup | recovery preview BACKUP ROOT... / list ID [--offset N] / file ID FILE_ID ARCHIVE_PATH / choose ID FILE_ID CANDIDATE_ID 또는 --clear / open ID FILE_ID CANDIDATE_ID / apply ID --approve / recent [--data-dir 절대경로]".into())
 }
}
fn run() -> Result<Value, String> {
    let mut args: Vec<_> = env::args().skip(1).collect();
    let directory = take_flag(&mut args, "--data-dir")?
        .map(PathBuf::from)
        .or_else(|| env::var_os("ROSEMARY_DATA_DIR").map(PathBuf::from));
    let request = parse(&mut args)?;
    let path = data_directory(directory)
        .map_err(|e| e.to_string())?
        .join("catalog.sqlite");
    let existing_curation_catalog = matches!(&request, Request::Curation(args)
        if args.first().is_some_and(|action| matches!(action.as_str(),"series-candidates"|"organize")));
    let c = if existing_curation_catalog
        || matches!(&request, Request::Reading(_) | Request::Personal(_))
    {
        Catalog::open_existing(path)
    } else {
        Catalog::open(path)
    }
    .map_err(|e| e.to_string())?;
    let result = match request {
        Request::Personal(r) => return personal_cli::run(c, r),
        Request::Intake(args) => return intake_cli::run(c, &args),
        Request::Curation(args) => return curation_cli::run(c, &args),
        Request::Backup => to_value(Library::new(c).create_backup().map_err(|e| e.to_string())?),
        Request::RecoveryPreview(backup, roots) => to_value(
            Library::new(c)
                .prepare_recovery(&backup, &roots)
                .map_err(|e| e.to_string())?,
        ),
        Request::RecoveryPage(id, offset) => to_value(
            Library::new(c)
                .recovery_page(&id, offset, 50, true)
                .map_err(|e| e.to_string())?,
        ),
        Request::RecoveryChoose(id, file, candidate) => to_value(
            Library::new(c)
                .choose_recovery_candidate(&id, &file, candidate.as_deref())
                .map_err(|e| e.to_string())?,
        ),
        Request::RecoveryFile(id, file, path) => to_value(
            Library::new(c)
                .offer_recovery_file(&id, &file, &path)
                .map_err(|e| e.to_string())?,
        ),
        Request::RecoveryOpen(id, file, candidate) => to_value(
            Library::new(c)
                .open_recovery_candidate(&id, &file, &candidate)
                .map_err(|e| e.to_string())?,
        ),
        Request::RecoveryApply(id) => to_value(
            Library::new(c)
                .apply_recovery(&id)
                .map_err(|e| e.to_string())?,
        ),
        Request::RecoveryRecent => to_value(
            Library::new(c)
                .recent_recovery()
                .map_err(|e| e.to_string())?,
        ),
        Request::Reading(q) => to_value(c.reading_queue(&q).map_err(|e| e.to_string())?),
        Request::Status => to_value(c.overview().map_err(|e| e.to_string())?),
        Request::List(q) => to_value(c.query(&q).map_err(|e| e.to_string())?),
        Request::Show(id) => to_value(c.detail(&id).map_err(|e| e.to_string())?),
        Request::Open(id) => to_value(Library::new(c).open_file(&id).map_err(|e| e.to_string())?),
        Request::Preview(p) => to_value(c.prepare_legacy_import(&p).map_err(|e| e.to_string())?),
        Request::Apply(id) => to_value(c.apply_legacy_import(&id).map_err(|e| e.to_string())?),
        Request::PreferencePreview(profile) => to_value(
            c.preview_legacy_preferences(&profile)
                .map_err(|e| e.to_string())?,
        ),
        Request::PreferenceApply(id, replace) => to_value(
            c.apply_legacy_preferences(&id, replace)
                .map_err(|e| e.to_string())?,
        ),
        Request::ImportStatus(id) => {
            to_value(c.legacy_import_status(&id).map_err(|e| e.to_string())?)
        }
        Request::Review(id, decision) => to_value(
            Library::new(c)
                .save_review(&id, &decision)
                .map_err(|e| e.to_string())?,
        ),
        Request::Reviews => to_value(Library::new(c).review_queue().map_err(|e| e.to_string())?),
        Request::Storage(path) => {
            let l = Library::new(c);
            to_value(
                match path {
                    Some(path) => l.set_storage(&path),
                    None => l.storage_settings(),
                }
                .map_err(|e| e.to_string())?,
            )
        }
        Request::RetentionPreview(ids) => to_value(
            Library::new(c)
                .prepare_retention(&ids)
                .map_err(|e| e.to_string())?,
        ),
        Request::RetentionApply(id) => to_value(
            Library::new(c)
                .apply_retention(&id)
                .map_err(|e| e.to_string())?,
        ),
        Request::RetentionStatus(id) => to_value(
            Library::new(c)
                .retention_status(&id)
                .map_err(|e| e.to_string())?,
        ),
    };
    result.map_err(|e| e.to_string())
}
fn main() -> ExitCode {
    match run().and_then(|v| serde_json::to_string(&v).map_err(|e| e.to_string())) {
        Ok(s) => {
            println!("{s}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}
