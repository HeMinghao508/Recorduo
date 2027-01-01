//! Keep five fixed family swatches per shadow setting, current roles, and visible custom images.
use super::*;
use std::{collections::HashSet,ops::Range};

pub(super) const ROW:f32=104.;
pub(super) fn visible(start:f32,clip:R,count:usize)->Range<usize>{
    let first=(((clip.1-start)/ROW).floor()as usize).saturating_sub(1).min(count);
    let last=(((clip.bottom()-start)/ROW).ceil()as usize).saturating_add(1).min(count);
    first..last.max(first)
}
#[derive(Default)]
struct LibraryView {
    clip: R,
    offset: f32,
    max: f32,
    wheel: scroll::Wheel,
    // A hotspot editor temporarily takes over the same modal surface.
    saved: Value,
    drag: [f32; 2],
    focus: String,
}

#[derive(Default)]
pub(in crate::ui) struct CursorPlan{
    library: LibraryView,
    family:String,shadow:bool,roles:usize,ids:Vec<usize>,
    requests:HashSet<String>,rev:u64,epoch:u64
}
impl CursorPlan{
    pub(super) fn visible_ids(&mut self,rows:&[Value]){
        self.ids.clear();
        self.ids.extend(rows.iter().filter_map(|v|v["id"].as_u64().map(|n|n as usize)));
    }
    fn keeps(&self,key:&str)->bool{
        if let Some(s)=key.strip_prefix("asset/custom/"){return s.parse().is_ok_and(|id|self.ids.contains(&id))}
        !key.starts_with("asset/role/")||self.roles>0
    }
    pub(in crate::ui) fn accepts(&self,args:&Value)->bool{
        args["epoch"]==self.epoch&&args["revision"]==self.rev&&self.keeps(strv(&args["cache"]))
    }
    pub(in crate::ui) fn queue(&mut self,images:&mut HashMap<String,Picture>,mut send:impl FnMut(&str,Value)->bool){
        if self.roles==0{return}
        self.requests.retain(|key|!key.starts_with("asset/custom/")||
            self.ids.iter().any(|id|key.strip_prefix("asset/custom/").and_then(|v|v.parse::<usize>().ok())==Some(*id)));
        images.retain(|key,_|self.keeps(key));
        let mut submit=|op:&str,cache:String,role:Option<&str>,id:usize,family:&str|{
            if images.contains_key(&cache)||self.requests.contains(&cache){return true}
            let args=json!({"revision":self.rev,"epoch":self.epoch,"cache":cache,"style":family,
                "shadow":self.shadow,"role":role,"id":id});
            if !send(op,args){return false}
            self.requests.insert(cache);
            true
        };
        for (i,role) in crate::inspector::pointer::ROLES.iter().take(self.roles).enumerate(){
            if !submit("cursor_tile",format!("asset/role/{i}"),Some(*role),i,&self.family){return}
        }
        if self.roles==6{
            for family in crate::inspector::pointer::FAMILIES{
                if family!=self.family&&!submit("cursor_tile",swatch(family,self.shadow),Some("arrow"),0,family){return}
            }
        }
        for &id in &self.ids{
            if !submit("cursor_tool_tile",format!("asset/custom/{id}"),None,id,&self.family){return}
        }
    }
}
pub(super) fn swatch(family:&str,shadow:bool)->String{
    format!("asset/family/{family}/{shadow}")
}
impl Ui{
    pub(super) fn load_cursor_plan(&mut self,page:&str){
        if page!="cursor"{
            if self.screen.cursors.roles>0{
                self.screen.cursors.roles=0;
                self.images.retain(|key,_|!key.starts_with("asset/custom/"));
            }
            return
        }
        let library=self.pop.dialog=="cursor_library";
        if library {
            let (op,args)=self.inspect("library","read",Value::Null);
            match commands::invoke(&self.host,op,args) {
                Ok(mut v)=>self.pop.form=v["settings"].take(),
                Err(e)=>{self.error(&e);self.close_cursor_library();return}
            }
        }
        let settings=&self.screen.right.values;
        let style=&settings["style"];
        let family=settings["family"].as_str().unwrap_or("tahoe");
        let shadow=flag(&style["Shadow"]);
        let rev=self.rev();
        let plan=&mut self.screen.cursors;
        let changed=family!=plan.family||shadow!=plan.shadow;
        if changed||rev!=plan.rev{
            self.images.retain(|key,_|!(key.starts_with("asset/custom/")||changed&&key.starts_with("asset/role/")));
        }
        plan.epoch=plan.epoch.wrapping_add(1);
        plan.roles=if library{10}else{6};
        plan.ids.clear();plan.requests.clear();
        plan.family=family.into();plan.shadow=shadow;plan.rev=rev;
    }
}
impl Ui {
    pub(in crate::ui) fn open_cursor_library(&mut self) {
        if self.screen.right.page != "cursor" || !self.pop.dialog.is_empty() { return; }
        self.pause();
        self.stop_scrolling();
        self.dialog("cursor_library", Value::Null);
        self.load_cursor_plan("cursor");
    }

    pub(in crate::ui) fn close_cursor_library(&mut self) {
        self.pop.dialog.clear();
        self.pop.form = Value::Null;
        self.screen.cursors.library = LibraryView::default();
        self.pt.focus = "panel:library".into();
        self.images.retain(|key, _| !key.starts_with("asset/custom/"));
        self.load_cursor_plan("cursor");
    }

    pub(in crate::ui) fn remember_cursor_library(&mut self) {
        let view = &mut self.screen.cursors.library;
        view.saved = self.pop.form.take();
        view.drag = self.pop.drag_offset;
        view.focus = self.pt.focus.clone();
        view.wheel.stop();
    }

    pub(in crate::ui) fn return_to_cursor_library(&mut self) {
        self.pop.pointer_image = None;
        let form = self.screen.cursors.library.saved.take();
        self.dialog("cursor_library", form);
        let view = &mut self.screen.cursors.library;
        self.pop.drag_offset = view.drag;
        self.pt.focus = std::mem::take(&mut view.focus);
    }

    pub(in crate::ui) fn cursor_library_wheel(&mut self, amount: f32, x: f32, y: f32) {
        let view = &mut self.screen.cursors.library;
        if view.clip.contains(x, y) {
            view.wheel.turn(&mut view.offset, view.max, amount, 64., self.effects && self.pt.down.is_none());
            self.pt.hover.clear();
        }
    }

    pub(in crate::ui) fn cursor_library_page(&mut self, key: u32) {
        let view = &self.screen.cursors.library;
        let offset = match key {
            33 => view.offset - view.clip.3,
            34 => view.offset + view.clip.3,
            35 => view.max,
            _ => 0.,
        };
        self.cursor_library_scroll(offset);
    }

    pub(in crate::ui) fn cursor_library_scroll(&mut self, offset: f32) {
        let view = &mut self.screen.cursors.library;
        view.wheel.stop();
        view.offset = offset.clamp(0., view.max);
        self.dirty = true;
    }

    pub(in crate::ui) fn cursor_library_modal(&mut self, b: &mut Board, r: R) {
        let rows = array(&self.pop.form["rows"]);
        let clip = R(r.0 + 20., r.1 + 62., r.2 - 32., (r.3 - 126.).max(1.));
        let total = 198. + rows.len() as f32 * ROW;
        let view = &mut self.screen.cursors.library;
        view.clip = clip;
        view.max = (total - clip.3).max(0.);
        view.offset = view.offset.min(view.max);
        b.more |= view.wheel.advance(&mut view.offset, view.max, b.dt);
        let offset = view.offset;
        let prev = b.clip.replace(clip);
        b.k.clip(clip);
        let start = clip.1 - offset;
        let mut f = Fields {
            b, ui: self, page: "library", x: clip.0, y: start,
            w: clip.2 - 12., s: &self.pop.form,
        };
        f.gallery();
        let note = if rows.is_empty() {
            "工程没有额外的工具指针。|No custom tool cursors."
        } else {
            "透明 PNG · ≤512 × 512 · ≤2 MiB|PNG · ≤512 × 512 · ≤2 MiB"
        };
        f.b.sub(R(f.x, f.y, f.w, 22.), note);
        let top = start + 198.;
        let range = visible(top, clip, rows.len());
        f.y = top + range.start as f32 * ROW;
        let visible_rows = &rows[range];
        for row in visible_rows {
            let id = num(&row["id"]) as usize;
            f.heading(&format!("{}    {} × {}    {} ({}, {})", id + 1, row["width"], row["height"],
                tr("热点|Hotspot", f.b.lang), row["x"], row["y"]));
            let tile = R(f.x, f.y, 60., 60.);
            f.b.k.rect(tile, f.b.t.control, f.b.opacity, 7.);
            if let Some(pic) = self.images.get(&format!("asset/custom/{id}")) {
                pic.show(f.b.k, tile.pad(4.).fit(pic.aspect()));
            }
            let width = (f.w - 72.) * 0.5;
            for (i, (op, label)) in [("replace", "替换|Replace"), ("hotspot", "热点|Hotspot"),
                ("restore", "还原原图|Restore")].iter().enumerate() {
                let dest = R(f.x + 68. + if i == 1 { width + 4. } else { 0. },
                    f.y + if i == 2 { 32. } else { 0. }, if i == 2 { f.w - 68. } else { width }, 28.);
                let key = format!("asset:{op}:{id}");
                f.b.btn(dest, if i == 2 && row["replaced"] != true { "" } else { &key }, label, 1);
            }
            f.y += 65.;
        }
        b.k.pop();
        b.clip = prev;
        self.screen.cursors.visible_ids(visible_rows);
        b.scroll_bar(clip, total, offset, "scroll:cursor_library");
        b.divider(clip.0, r.bottom() - 60., r.2 - 40.);
        b.btn(R(r.right() - 108., r.bottom() - 48., 88., 28.), "ok", "完成|Done", 2);
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn cursor_window_reaches_last_asset_and_bounds_requests(){
        let viewport=R(0.,50.,456.,520.);
        let range=visible(50.-59.*ROW,viewport,64);
        assert_eq!(range,58..64);
        assert_eq!(visible(50.,viewport,0),0..0);
        let mut plan=CursorPlan{roles:10,rev:3,epoch:10,..Default::default()};
        let mut images=HashMap::new();
        let rows:Vec<_>=(0..64).map(|i|json!({"id":i})).collect();
        for first in 0..60{
            plan.visible_ids(&rows[visible(50.-first as f32*ROW,viewport,64)]);
            plan.queue(&mut images,|_,_|true);
            assert!(plan.requests.len()<=17);
            plan.queue(&mut images,|_,_|panic!("duplicate work"));
        }
        assert!(plan.accepts(&json!({"revision":3,"epoch":10,"cache":"asset/custom/63"})));
        for (rev,epoch,id)in [(3,10,0),(2,10,63),(3,9,63)]{
            assert!(!plan.accepts(&json!({"revision":rev,"epoch":epoch,"cache":format!("asset/custom/{id}")})));
        }
    }
}
