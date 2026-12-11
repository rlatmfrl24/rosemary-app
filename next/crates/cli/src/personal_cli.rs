use rosemary_core::Catalog;
use serde_json::{Value, to_value};
pub enum Request {
    State(String),
    Favorite(String, bool),
    Follow(String, bool),
    Artists,
    Review(String, rosemary_core::ReviewDecision),
    Random(Vec<String>),
}
pub fn parse(args: &[String]) -> Result<Request, String> {
    let enabled = |s: &str| match s {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err("설정은 on/off입니다.".to_string()),
    };
    Ok(match args {
 [a,id] if a=="state"=>Request::State(id.clone()),
 [a,id,b] if a=="favorite"=>Request::Favorite(id.clone(),enabled(b)?),
 [a,name,b] if a=="follow"=>Request::Follow(name.clone(),enabled(b)?),
 [a,id,d] if a=="review"=>Request::Review(id.clone(),match d.as_str(){"keep"=>rosemary_core::ReviewDecision::Keep,"discard"=>rosemary_core::ReviewDecision::Discard,"clear"=>rosemary_core::ReviewDecision::Clear,_=>return Err("판단은 keep/discard/clear입니다.".into())}),
 [a] if a=="artists"=>Request::Artists,
 [a,ids @ ..] if a=="random"=>Request::Random(ids.to_vec()),
 _=>return Err("personal state FILE_ID | favorite FILE_ID on/off | follow NAME on/off | review FILE_ID keep/discard/clear | artists | random [EXCLUDED_WORK_ID...]".into())
 })
}
pub fn run(c: Catalog, r: Request) -> Result<Value, String> {
    let r = match r {
        Request::State(id) => to_value(c.personal_state(&id).map_err(|e| e.to_string())?),
        Request::Favorite(id, b) => to_value(c.set_favorite(&id, b).map_err(|e| e.to_string())?),
        Request::Follow(n, b) => to_value(c.follow_artist(&n, b).map_err(|e| e.to_string())?),
        Request::Review(id, d) => to_value(
            rosemary_core::Library::new(c)
                .save_stored_review(&id, &d)
                .map_err(|e| e.to_string())?,
        ),
        Request::Artists => to_value(c.followed_artists().map_err(|e| e.to_string())?),
        Request::Random(ids) => to_value(c.random_review(&ids).map_err(|e| e.to_string())?),
    };
    r.map_err(|e| e.to_string())
}
