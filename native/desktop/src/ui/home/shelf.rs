//! Visible recent-project rows and one overscan row on either side. Only
//! one media worker is used. A cancelled reply cannot update a new shelf.
use super::*;

mod projects;
pub(in crate::ui) use projects::ProjectTransition;
const MAX_COVERS: usize = 64;
#[derive(Default)]
pub(in crate::ui) struct CoverPlan {
    next: u64,
    active: Option<(u64, String, bool)>,
    wanted: Vec<String>,
    details: HashMap<String, Option<String>>,
}
#[cfg(test)]
impl CoverPlan{
    pub(super) fn detail(&self,path:&str)->Option<&str>{self.details.get(path).and_then(Option::as_deref)}
    pub(super) fn wanted_count(&self)->usize{self.wanted.len()}
}
impl CoverPlan {
    pub(in crate::ui) fn update(
        &mut self,
        mut wanted: Vec<String>,
        outgoing: &[String],
        covers: &mut HashMap<String, Picture>,
    ) -> Option<u64> {
        wanted.truncate(MAX_COVERS);
        self.wanted = wanted;
        // Only the destination may request work. Keep already decoded rows
        // from the outgoing layout until the transition ends.
        let outgoing = &outgoing[..outgoing.len().min(MAX_COVERS)];
        let keep = |path: &String| self.wanted.contains(path) || outgoing.contains(path);
        covers.retain(|path, _| keep(path));
        self.details.retain(|path, _| keep(path));
        if let Some((id, path, accept)) = &mut self.active
            && *accept
            && !self.wanted.contains(path)
        {
            *accept = false;
            return Some(*id);
        }
        None
    }
    pub(in crate::ui) fn queue(&mut self, submit: impl FnOnce(u64, &str) -> bool) {
        if self.active.is_some() {
            return;
        }
        let Some(path) = self.wanted.iter().find(|p| !self.details.contains_key(*p)) else {
            return;
        };
        let id = self.next.wrapping_add(1);
        if submit(id, path) {
            self.next = id;
            self.active = Some((id, path.clone(), true));
        }
    }
    pub(in crate::ui) fn finish(
        &mut self,
        id: u64,
        bytes: &[u8],
        covers: &mut HashMap<String, Picture>,
    ) {
        if !self
            .active
            .as_ref()
            .is_some_and(|(current, _, _)| *current == id)
        {
            return;
        }
        let (_, path, accept) = self.active.take().unwrap();
        if !accept {
            return;
        }
        let info = decode(bytes).map(|(picture, summary)| {
            covers.insert(path.clone(), picture);
            summary
        });
        self.details.insert(path, info);
    }
}

fn decode(bytes: &[u8]) -> Option<(Picture, String)> {
    let (max_w, max_h) = mio_media::Codecs::COVER_LIMIT;
    if bytes.len() < 24 || bytes.len() > 24 + (max_w * max_h * 4) as usize {
        return None;
    }
    let word = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
    let (width, height) = (word(8), word(12));
    let duration = f64::from_le_bytes(bytes[16..24].try_into().ok()?);
    if word(0) > max_w
        || word(4) > max_h
        || width.min(height) == 0
        || width.max(height) > 16384
        || !duration.is_finite()
        || duration <= 0.
        || duration > 604800.
    {
        return None;
    }
    Some((
        images::cover(bytes)?,
        format!("{}   ·   {width} × {height}", clock(duration)),
    ))
}

fn matches(entry: &Value, query: &str) -> bool {
    query.is_empty()
        || ["name", "title"]
            .iter()
            .any(|k| strv(&entry[*k]).to_lowercase().contains(query))
}

fn thumb_size(width: f32) -> (f32, f32) {
    let w = (width * 0.27).round_ties_even().clamp(79., 136.);
    (w, (w * 46. / 79.).round_ties_even())
}

fn fill(picture: &Picture, ink: &Ink, r: R) {
    let width = r.2.max(r.3 * picture.aspect());
    let height = width / picture.aspect();
    ink.clip(r);
    picture.show(
        ink,
        R(r.x() - width * 0.5, r.y() - height * 0.5, width, height),
    );
    ink.pop();
}

fn project_clip(list:R,top:f32)->R {
    R(list.0+12.,top,list.2-24.,(list.bottom()-top-124.).max(1.))
}

fn empty_hint(b: &Board, view: R, text: &str) {
    b.k.icon("folder", R(view.x()-25.,view.y()-43.,50.,50.), 38., b.t.dim, b.opacity);
    b.txt(R(view.0,view.y()+12.,view.2,32.), text, 13., false, 1, b.t.muted);
}

fn shortcuts(b:&Board,clip:R){
    let x=clip.0+5.;
    let w=clip.2-10.;
    let y=clip.bottom()+10.;
    b.k.rect(R(x,y,w,1.),b.t.edge,1.,0.);
    b.txt(R(x,y+7.,w,23.),"录制快捷键|Recording shortcuts",13.,true,0,b.t.text);
    for (i,(label,key)) in [
        ("暂停 / 继续|Pause / Resume","Ctrl + Shift + F9"),
        ("结束录制|Stop","Ctrl + Shift + F10"),
        ("最小化 / 恢复控制窗|Minimize / restore controls","Ctrl + Shift + F11"),
    ].into_iter().enumerate(){
        let y=y+32.+i as f32*24.;
        b.txt(R(x,y,w-110.,23.),label,12.,false,0,b.t.muted);
        b.txt(R(x+w-110.,y,110.,23.),key,12.,false,2,b.t.muted);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cover() -> Vec<u8> {
        let mut bytes = Vec::new();
        for size in [1u32, 1, 1920, 1080] {
            bytes.extend(size.to_le_bytes())
        }
        bytes.extend(12.25f64.to_le_bytes());
        bytes.extend([1, 2, 3, 255]);
        bytes
    }

    #[test]
    fn shelf_keeps_shortcuts_fixed_and_rows_visible_at_minimum_size(){
        for (w,h)in [(840.,480.),(912.,520.),(1280.,800.),(3440.,1440.)]{
            let list=HomeLayout::new(w,h).shelf;
            let normal=project_clip(list,list.1+48.);
            let recovery=project_clip(list,list.1+84.);
            let filtered=project_clip(list,list.1+118.);
            let stride=thumb_size(normal.2).1+10.;
            assert!(recovery.3>=3.*stride);
            assert!(filtered.3>=2.*stride);
            assert!((normal.bottom()-filtered.bottom()).abs()<0.001);
            assert!((normal.bottom()-recovery.bottom()).abs()<0.001);
            assert!((normal.bottom()+124.-list.bottom()).abs()<0.001);
        }
    }

    #[test]
    fn filtering_ignores_folders_and_extensions_and_shows_metadata() {
        let e = json!({"title":"周一 · 演示","name":"SAMPLE","path":"archive/SAMPLE.recorduo"});
        assert!(matches(&e, "sample") && matches(&e, "演示"));
        assert!(!matches(&e, "archive") && !matches(&e, "recorduo"));
        assert_eq!(thumb_size(200.), (79., 46.));
        assert_eq!(thumb_size(400.), (108., 63.));
        assert_eq!(thumb_size(1000.), (136., 79.));
        let mut bytes = cover();
        assert_eq!(decode(&bytes).unwrap().1, "00:12.25   ·   1920 × 1080");
        bytes[16..24].copy_from_slice(&f64::NAN.to_le_bytes());
        assert!(decode(&bytes).is_none());
        assert!(decode(&bytes[..15]).is_none());
    }

    #[test]
    fn full_size_cover_keeps_source_metadata_and_rejects_oversize_buffers() {
        let mut bytes = cover();
        let (w,h) = mio_media::Codecs::COVER_LIMIT;
        bytes[..4].copy_from_slice(&w.to_le_bytes());
        bytes[4..8].copy_from_slice(&h.to_le_bytes());
        bytes.resize(24 + (w * h * 4) as usize, 0);
        let (pic,summary) = decode(&bytes).unwrap();
        assert_eq!(pic.dimensions(), (w,h));
        assert!(summary.ends_with("1920 × 1080"));
        bytes.truncate(24 + ((w+1)*4) as usize);
        bytes[..4].copy_from_slice(&(w+1).to_le_bytes());
        bytes[4..8].copy_from_slice(&1u32.to_le_bytes());
        assert!(decode(&bytes).is_none());
    }

    #[test]
    fn cover_window_bounds_requests_cancels_and_rejects_late_replies() {
        let mut plan = CoverPlan::default();
        let mut pictures = HashMap::new();
        plan.update((0..500).map(|n| n.to_string()).collect(), &[], &mut pictures);
        assert_eq!(plan.wanted.len(), MAX_COVERS);
        plan.queue(|_, _| false);
        assert!(plan.active.is_none());
        plan.queue(|id, path| id == 1 && path == "0");
        plan.queue(|_, _| panic!("duplicate queued request"));
        assert_eq!(plan.update(vec!["B".into()], &[], &mut pictures), Some(1));
        assert_eq!(plan.update(vec!["B".into()], &[], &mut pictures), None);
        plan.finish(1, &cover(), &mut pictures);
        assert!(pictures.is_empty());
        plan.queue(|id, path| id == 2 && path == "B");
        plan.finish(1, &cover(), &mut pictures);
        assert!(pictures.is_empty());
        plan.finish(2, &cover(), &mut pictures);
        assert!(pictures.contains_key("B"));
        plan.queue(|_, _| panic!("already decoded"));
        plan.update(vec!["C".into()], &[], &mut pictures);
        assert!(pictures.is_empty() && plan.details.is_empty());
        plan.queue(|_, _| true);
        plan.finish(3, &[], &mut pictures);
        plan.queue(|_, _| panic!("do not loop on a failed source"));
        assert!(plan.details["C"].is_none());
    }

    #[test]
    fn cover_transition_retains_cached_rows_but_only_loads_the_destination() {
        let mut plan = CoverPlan::default();
        let mut pictures = HashMap::new();
        let old = vec!["shared".into(), "old".into(), "pending".into()];
        let new = vec!["shared".into(), "new".into()];
        plan.update(old.clone(), &[], &mut pictures);
        for id in 1..=2 {
            plan.queue(|_, _| true);
            plan.finish(id, &cover(), &mut pictures);
        }
        plan.queue(|_, path| path == "pending");
        assert_eq!(plan.update(new.clone(), &old, &mut pictures), Some(3));
        plan.finish(3, &cover(), &mut pictures);
        assert!(!pictures.contains_key("pending"));
        assert!(pictures.contains_key("old") && plan.detail("old").is_some());
        plan.queue(|_, path| path == "new");
        plan.finish(4, &cover(), &mut pictures);
        assert_eq!(pictures.len(), 3);
        plan.queue(|_, _| panic!("outgoing rows must not request work"));

        // Reverse before the animation finishes, then settle on the first view.
        plan.update(old.clone(), &new, &mut pictures);
        assert!(pictures.contains_key("new") && plan.detail("new").is_some());
        plan.update(old, &[], &mut pictures);
        assert!(!pictures.contains_key("new") && !plan.details.contains_key("new"));
        assert!(pictures.contains_key("old") && pictures.contains_key("shared"));
        plan.queue(|_, path| path == "pending");
        assert!(plan.active.is_some());
    }

    #[test]
    fn cover_transition_bounds_each_layout_independently() {
        let mut plan = CoverPlan::default();
        let mut pictures = HashMap::new();
        let old: Vec<_> = (0..500).map(|n| n.to_string()).collect();
        plan.details.extend(old.iter().map(|path| (path.clone(), None)));
        let new = (0..500).map(|n| format!("new-{n}")).collect();
        plan.update(new, &old, &mut pictures);
        assert_eq!(plan.wanted.len(), MAX_COVERS);
        assert_eq!(plan.details.len(), MAX_COVERS);
        assert!(plan.details.contains_key("0"));
        assert!(!plan.details.contains_key(&MAX_COVERS.to_string()));
    }
}

impl Ui {
    pub(super) fn draw_shelf(&mut self, b: &mut Board, list: R) {
        let x = list.0 + 12.;
        let w = list.2 - 24.;
        let query = self.lobby.search.trim().to_lowercase();
        let entries = &self.lobby.entries;
        let count = if query.is_empty() {
            entries.len()
        } else {
            entries.iter().filter(|e| matches(e, &query)).count()
        };
        let heading=tr("最近工程|Recent projects",b.lang);
        b.txt(R(x+5.,list.1,158.,51.),heading,16.,true,0,b.t.text);
        if count>0{
            b.txt(R(x+13.+b.k.text_width(heading,16.,true), list.1, 46., 51.),&count.to_string(),11.,true,0,b.t.muted);
        }
        let search=R(list.right()-44.,list.1+10.,31.,31.);
        b.button(search,"search","\u{e721}",0,"搜索工程|Search projects",Value::Null);
        let mut top=list.1+47.;
        let editing=self.search_editing();
        if !query.is_empty()||editing{
            let field=R(x,top,w,34.);
            let entry=R(x,top,w-if editing{62.}else{31.},34.);
            b.button(entry,"search_field","",1,"搜索工程|Search projects",Value::Null);
            if editing{
                b.button(R(field.right()-59.,top+3.,28.,28.),"ok","✓",0,"完成|Done",Value::Null);
            }else{
                b.label(R(x+10.,top,w-51.,34.),&self.lobby.search.replace('|',"｜"));
            }
            b.button(R(field.right()-28.,top+3.,28.,28.),if editing{"cancel"}else{"search_clear"},"×",0,"清除搜索|Clear search",Value::Null);
            top+=40.;
        }
        if self.lobby.shelf["recovery"] == true {
            b.btn(
                R(x, top, w, 29.),
                "recover",
                "恢复未保存的工程|Recover autosave",
                1,
            );
            top += 36.;
        }
        let clip = project_clip(list,top);
        b.clip = Some(clip);
        b.k.clip(clip);
        let (tw, th) = thumb_size(w);
        let stride=th+10.;
        let total = stride * count as f32;
        self.lobby.max = (total - clip.3).max(0.);
        self.lobby.offset = self.lobby.offset.clamp(0., self.lobby.max);
        let rows = clip.1 - self.lobby.offset;
        let mut wanted=Vec::new();
        let first=((self.lobby.offset/stride).floor() as usize).saturating_sub(1);
        for (row, (i, entry)) in entries
            .iter()
            .enumerate()
            .filter(|(_, e)| matches(e, &query))
            .enumerate()
            .skip(first)
        {
            let y = rows + row as f32 * stride;
            if y >= clip.bottom() + stride {
                break;
            }
            let path = strv(&entry["path"]);
            let missing = entry["missing"] == true;
            if !missing && wanted.len() < MAX_COVERS {
                wanted.push(path.to_owned())
            }
            if y + stride <= clip.1 || y >= clip.bottom() {
                continue;
            }
            let area=R(x,y,w,stride);
            let id=format!("recent:{i}");
            let selected=self.lobby.selected==Some(i);
            b.button(R(x,y,w-27.,stride),&id,"",if selected{5}else{0},path,json!(i));
            let thumb=R(x+5.,y+5.,tw,th);
            b.k.surface(thumb,8.,Some(b.t.track),None,1.);
            let detail = self.lobby.cover_plan.details.get(path);
            let failed = missing || detail.is_some_and(Option::is_none);
            let title = strv(&entry["title"]);
            if let Some(pic) = self.lobby.covers.get(path) {
                fill(pic, b.k, thumb);
                b.k.mask_outside(thumb,8.,if selected{b.t.tint}else{b.t.panel});
            } else if failed {
                b.txt(
                    thumb,
                    &title.chars().take(2).collect::<String>(),
                    16.,
                    true,
                    1,
                    b.t.muted,
                )
            }
            b.k.surface(thumb,8.,None,Some(b.t.edge),1.);
            let mut tx = thumb.right() + 11.;
            if entry["pinned"] == true {
                b.k.icon("pin",R(tx,area.y()-24.,14.,23.),13.,b.t.blue,b.opacity);
                tx+=16.;
            }
            let width = area.right() - tx - 33.;
            let status = if missing {
                "文件已移动或丢失|File missing"
            } else if failed {
                "预览不可用|Preview unavailable"
            } else {
                detail
                    .and_then(Option::as_deref)
                    .unwrap_or("正在读取…|Loading…")
            };
            b.txt(
                R(tx, area.y() - 24., width, 23.),
                title,
                13.,
                true,
                0,
                b.t.text,
            );
            b.txt(
                R(tx, area.y() + 1., width, 22.),
                status,
                11.,
                false,
                0,
                if failed { b.t.red } else { b.t.muted },
            );
            b.name(&id,title,access::Kind::Choice);
            if let Some(item)=b.hits.last_mut().filter(|h|h.id==id){
                item.checked=self.lobby.selected==Some(i);
            }
            let more=R(area.right()-27.,area.y()-13.5,27.,27.);
            let menu=format!("more:{i}");
            b.button(more,&menu,"",0,"管理工程|Manage project",json!(i));
            let scale=b.icon_scale(&menu);
            b.k.icon_scaled("itemMenu",more,17.,scale,b.t.text,b.opacity);
        }
        if count == 0 {
            let text = if query.is_empty() {
                "拖入视频或工程，开始编辑|Drop a video or project here"
            } else {
                "没有匹配的工程|No matching projects"
            };
            empty_hint(b, clip, text);
        }
        b.k.pop();
        b.clip = None;
        b.scroll_bar(clip, total, self.lobby.offset, "scroll:shelf");
        shortcuts(b,clip);
        self.queue_cover(wanted);
    }
}
