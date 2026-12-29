use super::{Caller, Control, Reply, guard, unavailable};
use crate::{life, turn::TurnError};
use serde_json::{Map, Value};

pub(super) async fn handle(control: &Control, caller: &Caller, input: Map<String, Value>) -> Reply {
    guard::strictLocalWith(caller, "请在本机生活页面操作")?;
    if caller.agentOperation {
        return Err(TurnError::forbidden("请使用生活工具").into());
    }
    let command = serde_json::from_value(Value::Object(input))
        .map_err(|_| TurnError::bad("生活操作参数无效"))?;
    let result = life::run(control.data.clone(), command, life::Access::Page, None).await?;
    Ok((
        serde_json::to_value(result).map_err(|_| unavailable())?,
        "成功",
    ))
}
