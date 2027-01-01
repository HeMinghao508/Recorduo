use super::*;
pub(super) fn describe(plan: &Review) -> Value {
    json!({"plan":{"cuts":plan.cuts(),"protected":plan.actions(),"chosen":plan.trims(),
     "count":plan.count(),"blocked":plan.protected(),"removed":plan.removed()}})
}
impl Speech {
    pub fn listen(
        &self,
        e: &Editor,
        index: Option<usize>,
        after: bool,
    ) -> Result<mio_transcription::review::Audition> {
        self.review
            .lock()
            .unwrap()
            .as_ref()
            .ok_or("请重新分析")?
            .listen(e.history.current(), &e.automatic.full, index, after)
    }
    pub(super) fn modify(
        &self,
        e: &mut Editor,
        op: &str,
        index: Option<usize>,
        head: f64,
    ) -> Result<Value> {
        let mut r = self.review.lock().map_err(|_| "审核忙")?;
        if op == "close" {
            r.take();
            return Ok(Value::Null);
        }
        if op == "matches" {
            let valid = r
                .as_ref()
                .is_some_and(|plan| plan.matches(e.history.current(), &e.automatic.full));
            if !valid {
                r.take();
            }
            return Ok(json!({"valid":valid}));
        }
        let plan = r.as_mut().ok_or("请重新分析")?;
        if !plan.matches(e.history.current(), &e.automatic.full) {
            r.take();
            return Err("口播分析已过期".into());
        }
        match op {
            "toggle" => {
                let i = index.ok_or("缺少编号")?;
                let was = *plan.trims().get(i).ok_or("无效的编号")?;
                plan.select(i, !was)?;
                Ok(describe(plan))
            }
            "apply" if plan.count() > 0 && head.is_finite() => {
                let t = plan.apply(&mut e.history, &e.automatic.full, head)?;
                let mut response = post(e, t, None);
                response["protectedCount"] = plan.protected().into();
                r.take();
                Ok(response)
            }
            _ => Err("请选择要裁剪的停顿".into()),
        }
    }
}
pub(crate) fn speech_review(
    state: &crate::Shared,
    revision: u64,
    op: String,
    index: Option<usize>,
    head: f64,
) -> Result<Value> {
    let mut guard = state.editor.lock().map_err(|_| "工程忙")?;
    let e = current(&mut guard, revision)?;
    if op == "enable" || op == "disable" || op == "level" {
        let mut p = e.history.current().as_ref().clone();
        let d = &mut Arc::make_mut(&mut p.metadata)["Ducking"];
        if d["Regions"].as_array().is_none_or(|r| r.is_empty())
            || (d["Microphone"] == true) != !e.history.current().metadata["Microphone"].is_null()
        {
            return Err("需重新分析旁白".into());
        }
        if op == "level" {
            let db = index
                .filter(|i| (1..=30).contains(i))
                .ok_or("应在 1 至 30 分贝内")?;
            d["ReductionDb"] = db.into();
        } else {
            d["Enabled"] = (op == "enable").into()
        }
        e.commit_group(p, (op == "level").then_some("duck:gain"));
        return Ok(json!({"session":e.session(),"head":head}));
    }
    state.speech.modify(e, &op, index, head)
}
