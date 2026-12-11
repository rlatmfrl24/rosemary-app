use rosemary_core::{Catalog, Intake};
use serde_json::{Value, to_value};
pub fn run(c: Catalog, args: &[String]) -> Result<Value, String> {
    let i = Intake::new(c);
    match args {
        [a] if a=="settings"=>to_value(i.settings().map_err(|e|e.to_string())?),
        [a,p] if a=="suggest"=>to_value(i.legacy_suggestion(std::path::Path::new(p)).map_err(|e|e.to_string())?),
        [a,p] if a=="configure"=>to_value(i.configure(serde_json::from_slice(&std::fs::read(p).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?),
        [a] if a=="status"=>to_value(i.status(0).map_err(|e|e.to_string())?),
        [a,n] if a=="status"=>to_value(i.status(n.parse().map_err(|_|"offset은 0 이상의 정수입니다.")?).map_err(|e|e.to_string())?),
        [a] if a=="start"=>to_value(i.start().map_err(|e|e.to_string())?),
        [a] if a=="crawl"=>to_value(i.crawl_step().map_err(|e|e.to_string())?),
        [a] if a=="dispatch"=>to_value(i.dispatch_next().map_err(|e|e.to_string())?),
        [a,key] if a=="dispatch"=>to_value(i.dispatch_item(key).map_err(|e|e.to_string())?),
        [a] if a=="sync"=>to_value(i.sync_downloads().map_err(|e|e.to_string())?),
        [a,key,p] if a=="connect"=>to_value(i.connect_archive(key,std::path::Path::new(p)).map_err(|e|e.to_string())?),
        _=>return Err("intake settings | suggest PROFILE | configure JSON_FILE | status [OFFSET] | start | crawl | dispatch | sync | connect SOURCE_KEY ZIP_PATH".into()),
    }.map_err(|e|e.to_string())
}
