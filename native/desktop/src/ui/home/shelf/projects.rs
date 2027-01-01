//! The project home is separate from device selection. Hit IDs always refer
//! to the original shelf entry, including after a search or a sort.
use super::*;
mod transition;
pub(in crate::ui) use transition::ProjectTransition;
use transition::Tile;

const GAP: f32 = 14.;
const CAPTION: f32 = 52.;
const SIDE: f32 = 176.;
const LEFT: f32 = SIDE + 32.;

#[derive(Clone, Copy)]
struct Layout {
    view: R,
    cols: usize,
    width: f32,
    stride: f32,
    grid: bool,
    recovery: bool,
}

impl Layout {
    fn new(ui: &Ui) -> Self {
        Self::mode(ui, !flag(&ui.prefs["historyList"]))
    }
    fn mode(ui: &Ui, grid: bool) -> Self {
        let recovery = flag(&ui.lobby.shelf["recovery"]);
        let top = 112. + if recovery { 44. } else { 0. } + if grid { 0. } else { 27. };
        let view = R(LEFT, top, (ui.w - LEFT - 22.).max(1.), (ui.h - top - 17.).max(1.));
        let cols = if grid { (((view.2 + GAP) / 205.) as usize).clamp(1, 10) } else { 1 };
        let width = (view.2 + GAP) / cols as f32 - GAP;
        let stride = if grid { (width * 9. / 16.).clamp(96., 192.).round() + CAPTION + GAP } else { 74. };
        Self { view, cols, width, stride, grid, recovery }
    }

    fn total(self, count: usize) -> f32 {
        count.div_ceil(self.cols) as f32 * self.stride - if self.grid { GAP } else { 0. }
    }

    fn window(self, offset: f32, count: usize) -> std::ops::Range<usize> {
        let start = (offset / self.stride).floor() as usize;
        let end = ((offset + self.view.3) / self.stride).ceil() as usize;
        (start.saturating_sub(1) * self.cols).min(count)..((end + 1) * self.cols).min(count)
    }

    fn slot(self, pos: usize, offset: f32) -> R {
        R(self.view.0 + (pos % self.cols) as f32 * (self.width + GAP),
          self.view.1 + (pos / self.cols) as f32 * self.stride - offset,
          self.width, self.stride - if self.grid { GAP } else { 4. })
    }
}

impl Ui {
    fn sort_key(&self) -> u8 {
        self.prefs["historySort"].as_u64().unwrap_or(0).min(2) as u8
    }
    fn pins_first(&self) -> bool {
        self.prefs["historyPins"] != false
    }
    fn ordered_projects(&self) -> Vec<usize> {
        let query = self.lobby.search.trim().to_lowercase();
        let entries = &self.lobby.entries;
        let hits = (0..entries.len()).filter(|&i| matches(&entries[i], &query));
        history::order(entries, hits, self.lobby.history_filter, self.sort_key(),
            flag(&self.prefs["historyReverse"]), self.pins_first())
    }
    pub(in crate::ui) fn library_layout(&self) -> (Vec<usize>, usize, f32, f32) {
        let layout = Layout::new(self);
        (self.ordered_projects(), layout.cols, layout.stride, layout.view.3)
    }

    pub(in crate::ui) fn project_action(&mut self, action: &str, key: &str, value: &Value) {
        if !self.library_visible() { return }
        let reverse = flag(&self.prefs["historyReverse"]);
        match action {
            "history_sort" => {
                let sort = self.sort_key() as usize;
                let mut choices: Vec<_> = history::SORTS.iter().enumerate()
                    .map(|(i, s)| ((*s).into(), "history_order".into(), json!(i))).collect();
                let dir = if reverse { "反向|Reversed" } else { "默认|Default" };
                let pins = if self.pins_first() { "开启|On" } else { "关闭|Off" };
                choices.push((format!("{}\t{}",self.text("反转顺序|Reverse order"),self.text(dir)),
                    "history_reverse".into(),json!(!reverse)));
                choices.push((format!("{}\t{}",self.text("置顶优先|Pinned first"),self.text(pins)),
                    "history_pins".into(),json!(!self.pins_first())));
                self.menu("history_sort", choices);
                self.pop.checked = Some(sort);
                self.pop.selected = sort;
                return
            }
            "history_filter" => {
                let Ok(n) = key.parse::<u8>() else { return };
                if n as usize >= history::FILTERS.len() { return }
                self.lobby.history_filter = n;
            }
            "history_grid" | "history_list" => return self.switch_project_view(action == "history_list"),
            "history_order" => {
                self.prefs["historySort"] = json!(value.as_u64().unwrap_or(0).min(2));
                self.prefs["historyReverse"] = json!(false);
            }
            "history_reverse" => self.prefs["historyReverse"] = json!(!reverse),
            "history_pins" => self.prefs["historyPins"] = json!(!self.pins_first()),
            _ => return,
        }
        if action != "history_filter" || self.lobby.view_transition.is_some() { self.remember() }
        self.lobby.offset = 0.;
        self.lobby.wheel.stop();
        self.lobby.view_transition = None;
        self.lobby.history_changed=self.effects.then(Instant::now);
        self.lobby.selected = None;
        self.pt.hover.clear();
        self.dirty = true;
    }

    pub(in crate::ui) fn project_home(&mut self, b: &mut Board) {
        HOME_TOOLS.set(101.);
        self.brand(b, R(16.,8.,24.,24.));
        b.divider(0., 39., self.w);
        let layout = Layout::new(self);
        let order = self.ordered_projects();
        let list = self.project_progress(layout, order.is_empty(), b);
        self.project_sidebar(b);
        self.project_header(b, &layout, order.len(), list);
        if order.is_empty() {
            self.lobby.offset = 0.;
            self.lobby.max = 0.;
            self.empty_projects(b, layout.view);
            self.queue_cover(Vec::new());
            return
        }
        self.project_rows(b, layout, &order, list);
    }

    fn project_sidebar(&mut self, b: &mut Board) {
        let rail = R(12., 48., SIDE, self.h - 60.);
        b.k.rect(R(rail.right(),40.,1.,self.h-40.),b.t.edge,0.7,0.);
        let row = |y,h| R(rail.0 + 10., y, rail.2 - 20., h);
        let record = row(rail.1 + 8., 36.);
        b.button(record, "collapse_toolbar", "", 0, "返回录制工具栏|Back to recorder", Value::Null);
        let scale = b.icon_scale("collapse_toolbar");
        let dx = 21.;
        let radius = 6. * scale;
        b.k.circle(record.0 + dx, record.y(), radius, 0xff534d, 1.);
        let ring = 8. * scale;
        b.k.edge(R(record.0+dx-ring,record.y()-ring,2.*ring,2.*ring),0xff534d,0.68,ring,1.);
        b.txt(R(record.0+39.,record.1,record.2-41.,record.3),"新建录制|New recording",13.,true,0,b.t.text);
        b.name("collapse_toolbar","新建录制|New recording",access::Kind::Button);
        nav_item(b,row(record.bottom()+5.,34.),"open","folder","打开工程|Open project","打开工程或视频|Open project or video",false);
        let top = record.bottom()+55.;
        b.divider(rail.0+18.,top-8.,rail.2-36.);
        let footer = [
            ("settings","prefs","外观设置|Appearance"),
            ("feedback","contact","反馈与关于|Feedback & about"),
        ];
        let footer_top = rail.bottom()-11.-footer.len() as f32*32.;
        let step = ((footer_top-top-11.)/5.).clamp(31.,39.);
        let mut selected = None;
        for (n, (i, glyph)) in [(0usize,"allProjects"), (3,"pin"), (1,"time"), (2,"calendar"), (4,"warning")].into_iter().enumerate() {
            let label = history::FILTERS[i];
            let tip = match i {
                1=>"过去 7 天内修改的工程|Modified in the last 7 days",
                2=>"过去 30 天内修改的工程|Modified in the last 30 days",
                _=>label,
            };
            let r = row(top+n as f32*step,step-2.);
            let active = i == self.lobby.history_filter as usize;
            if active { selected = Some([r.0-rail.0+4., r.y()-rail.1]); }
            nav_item(b,r,&format!("history_filter:{i}"),glyph,label,tip,active);
        }
        self.lobby.history_dot.paint(b,rail,selected);
        b.divider(rail.0+18.,footer_top-6.,rail.2-36.);
        for (i,(id,glyph,label)) in footer.into_iter().enumerate() {
            nav_item(b,row(footer_top+i as f32*32.,31.),id,glyph,label,label,false);
        }
    }

    fn project_header(&self,b:&mut Board,layout:&Layout,count:usize,list:f32) {
        let v = layout.view;
        let title = history::FILTERS[self.lobby.history_filter as usize];
        let group = R(v.right()-71., 55., 71., 32.);
        let sort = R(group.0-10.-if b.lang.wide(){153.}else{120.},group.1,if b.lang.wide(){153.}else{120.},32.);
        let room = (sort.0-v.0-10.-if b.lang.wide(){197.}else{154.}).clamp(124.,238.);
        let search = R(sort.0-10.-room,group.1,room,32.);
        let heading = R(v.0,48.,search.0-v.0-6.,44.);
        let label = tr(title,b.lang);
        let caption = b.k.text_width(label,19.,true);
        b.txt(heading,title,19.,true,0,b.t.text);
        if caption+49. < heading.2 {
            b.txt(R(v.0+caption+10.,50.,39.,44.),&count.to_string(),13.,true,0,b.t.muted);
        }
        let editing = self.search_editing();
        let clear = !self.lobby.search.is_empty();
        let id = if clear || editing { "search_field" } else { "search" };
        let reserve = if editing { 56. } else if clear { 28. } else { 0. };
        let r = R(search.0, search.1, search.2 - reserve, search.3);
        b.hit(r, id, "搜索工程|Search projects", Value::Null);
        b.name(id, "搜索工程|Search projects", access::Kind::Button);
        if editing {
            // The inline editor paints the focused field using this same hit area.
            b.button(R(search.right()-54.,search.1+2.,26.,28.),"ok","✓",0,"完成|Done",Value::Null);
        } else {
            let (hover,press,_) = b.anim(id,None);
            let edge = if b.focus==id && self.pt.focus_visible {Some(b.t.selected)} else {None};
            let bg = blend_rgb(b.t.panel,b.t.control,0.46*hover+0.35*press);
            b.k.surface(search.center(search.2,25.),7.,Some(bg),edge,b.opacity);
            let scale=b.icon_scale(id);
            b.k.icon_scaled("searchShelf",R(r.0+6.,r.1,18.,r.3),15.,scale,b.t.muted,b.opacity);
            let text = if clear{self.lobby.search.replace('|',"｜")}else{self.text("搜索工程|Search").into()};
            b.txt(R(r.0+26.,r.1,r.2-31.,r.3),&text,13.,false,0,if clear{b.t.text}else{b.t.dim});
        }
        if clear || editing {
            b.button(R(search.right()-26.,search.1+2.,26.,28.),if editing{"cancel"}else{"search_clear"},"×",0,"清除搜索|Clear search",Value::Null);
        }
        b.button(sort,"history_sort","",0,"排列方式|Sort projects",Value::Null);
        let up = flag(&self.prefs["historyReverse"]) ^ (self.sort_key()==2);
        let scale=b.icon_scale("history_sort");
        b.k.icon_scaled(if up{"sortUp"}else{"sortDown"},R(sort.0+8.,sort.1,16.,32.),16.,scale,b.t.muted,b.opacity);
        b.txt(R(sort.0+27.,sort.1,sort.2-48.,sort.3),history::SORTS[self.sort_key() as usize],13.,false,0,b.t.text);
        b.k.icon_scaled("chevronDown",R(sort.right()-22.,sort.1,16.,sort.3),12.,scale,b.t.text,b.opacity);
        let segments = group.center(68., group.3);
        b.k.rect(R(group.0-5.,group.y()-8.,1.,16.),b.t.edge,0.8,0.);
        for (i,(id,label)) in [("history_grid","网格视图|Grid view"),("history_list","列表视图|List view")].into_iter().enumerate() {
            let on = layout.grid == (i==0);
            let r=R(segments.0+i as f32*34.,segments.1,34.,segments.3);
            let (_,ink)=flat_item(b,r,id,label,label,Some(on));
            let scale=b.icon_scale(id);
            b.k.icon_scaled(if i==0{"grid"}else{"list"},r,17.,scale,ink,b.opacity);
        }
        if layout.recovery {
            b.button(R(v.0,106.,v.2,34.),"recover","恢复未保存的工程|Recover unsaved project",1,"",Value::Null);
        }
        if list > 0.5 {
            let y = layout.content_top(list) - 28.;
            let _columns=b.k.opacity_layer(R(v.0,y,v.2,28.),curve(2.*list-1.));
            b.sub(R(v.0,y,160.,24.),"项目名称|Project name");
            b.sub(R(v.right()-340.,y,120.,24.),"分辨率|Resolution");
            b.sub(R(v.right()-216.,y,165.,24.),"修改时间|Modified");
            b.divider(v.0,y+27.,v.2);
        }
    }

    fn empty_projects(&self, b: &mut Board, view: R) {
        let text = if !self.lobby.search.trim().is_empty() {
            "没有匹配的工程|No matching projects"
        } else {
            match self.lobby.history_filter {
                0 => "拖入视频或打开工程，开始编辑|Drop a video or open a project to start",
                3 => "在工程菜单中选择「置顶」|Pin a project from its menu",
                4 => "没有失效的工程|No missing projects",
                _ => "这个时间段内没有修改的工程|No projects modified in this period",
            }
        };
        empty_hint(b, view, text);
    }

    fn project_rows(&mut self,b:&mut Board,l:Layout,order:&[usize],list:f32) {
        let total=l.total(order.len());
        self.lobby.max=(total-l.view.3).max(0.);
        self.lobby.offset=self.lobby.offset.clamp(0.,self.lobby.max);
        let offset=self.lobby.offset;
        let destination=l.window(offset,order.len());
        let transition=self.lobby.view_transition.as_ref();
        let other=transition.map(|s| (Layout::mode(self,!l.grid),s.other_offset));
        let source=other.map(|(layout,at)| layout.window(at,order.len()))
            .unwrap_or_else(|| destination.clone());
        let top=l.content_top(list);
        let v=R(l.view.0,top,l.view.2,l.view.bottom()-top);
        let fade = self.lobby.history_changed.filter(|_| self.effects)
            .map_or(1., |at| (at.elapsed().as_secs_f32()/0.15).min(1.));
        b.more |= fade<1.;
        let _group=b.k.opacity_layer(v,0.54+0.46*curve(fade));
        let (mut wanted,mut outgoing)=(Vec::new(),Vec::new());
        b.k.clip(v);
        b.clip=Some(v);
        // Draw the union of the two viewports once, retaining only the
        // destination's normal prefetch budget. A key can never have two hits.
        let (first,last)=if source.start<destination.start { (&source,&destination) } else { (&destination,&source) };
        for pos in first.clone().chain(first.end.max(last.start)..last.end) {
            let index=order[pos];
            let entry=&self.lobby.entries[index];
            let path=strv(&entry["path"]);
            if !flag(&entry["missing"]) {
                if destination.contains(&pos) && wanted.len()<MAX_COVERS {
                    wanted.push(path.to_owned());
                } else if transition.is_some() && source.contains(&pos) && outgoing.len()<MAX_COVERS {
                    outgoing.push(path.to_owned());
                }
            }
            let mut end=l.slot(pos,offset);
            let mut start=end;
            if let (Some(s),Some((layout,at)))=(transition,other) {
                let origin=s.origin(path,pos);
                start=layout.slot(if s.from_grid==layout.grid {origin} else {pos},at);
                if s.from_grid==l.grid { end=l.slot(origin,offset); }
            }
            let tile=if l.grid { Tile::new(end,start,list) } else { Tile::new(start,end,list) };
            if tile.rect.bottom()>v.1 && tile.rect.1<v.bottom(){
                self.project_item(b,index,tile);
            }
        }
        b.clip=None;
        b.k.pop();
        drop(_group);
        b.scroll_bar(R(l.view.0,l.view.1,l.view.2+13.,l.view.3),total,offset,"scroll:shelf");
        self.queue_transition_covers(wanted,&outgoing);
    }

    fn project_item(&self,b:&mut Board,index:usize,tile:Tile) {
        let Tile {rect,cover,radius,title:mut label,date:date_rect,more,details}=tile;
        let entry=&self.lobby.entries[index];
        let path=strv(&entry["path"]);
        let title=strv(&entry["title"]);
        let title=if title.is_empty(){strv(&entry["name"])}else{title};
        let missing=flag(&entry["missing"]);
        let pinned=flag(&entry["pinned"]);
        let when=history::when(entry,b.lang);
        let id=format!("recent:{index}");
        let selected=self.lobby.selected==Some(index);
        let (hover,press,on)=b.anim(&id,Some(selected));
        let focused=b.focus==id && self.pt.focus_visible;
        let hot=if focused{1.}else{hover};
        b.hit(rect,&id,path,json!(index));
        if access::listening(){
            let name=if missing{format!("{} · {}",title,self.text("文件缺失，按 Enter 重新链接|Missing file. Press Enter to relink"))}else{title.into()};
            b.name(&id,&name,access::Kind::Choice);
        }
        if let Some(item)=b.hits.last_mut().filter(|h|h.id==id){item.checked=selected}
        // Only the preview moves on press. Keep labels and the menu anchored.
        let thumb=cover.pad(press*0.9);
        if details>0. {
            b.k.rect(R(rect.0,rect.bottom()+1.,rect.2,1.),b.t.edge,0.55*details,0.);
        }
        let meta=self.lobby.cover_plan.details.get(path);
        let failed=missing||meta.is_some_and(Option::is_none);
        if let Some(pic)=self.lobby.covers.get(path) {
            fill(pic,b.k,thumb);
        }else{
            b.k.rect(thumb,b.t.panel,1.,0.);
            b.k.icon(if failed{"folder"}else{"doc"},thumb,thumb.3.min(81.)/3.,b.t.muted,0.74);
        }
        if hot>0. { b.k.rect(thumb,b.t.text,0.065*hot,0.); }
        if press>0. { b.k.rect(thumb,0,0.12*press,0.); }
        b.k.mask_outside(thumb,radius,b.t.base);
        if on>0. || focused {
            b.k.surface(thumb.pad(0.75),radius-0.75,None,Some(b.t.blue),if focused{1.}else{on});
        }
        let mut spec="—";
        if let Some(Some(summary))=meta && let Some((duration,res))=summary.split_once('·'){
            spec=res.trim();
            let duration=duration.split('.').next().unwrap_or(duration);
            let w=(b.k.text_width(duration,10.5,true)+11.).min(thumb.2-8.);
            let badge=R(thumb.right()-w-5.,thumb.bottom()-21.,w,17.);
            b.k.rect(badge,0x08080a,0.76,4.);
            b.txt(badge,duration,10.5,true,1,0xffffff);
        }
        if pinned {
            b.k.icon("pin",R(label.0,label.1,14.,25.),14.,b.t.blue,b.opacity);
            label.0+=18.;
            label.2=(label.2-18.).max(12.);
        }
        let title_color=blend_rgb(b.t.text,b.t.blue,on);
        b.txt(label,&title.replace('|',"｜"),13.5,true,0,title_color);
        let date=if missing{self.text("文件缺失 · 重新链接|Missing · Relink")}else{&when};
        let color=if missing{b.t.red}else{b.t.muted};
        b.txt(date_rect,date,11.5+0.5*details,false,0,color);
        if details>0. {
            let res=R(date_rect.0-124.,label.1,119.,25.);
            let _=b.k.text(spec,res,11.5,false,0,b.t.muted,b.opacity*details);
        }
        let menu=format!("more:{index}");
        b.button(more,&menu,"",0,"管理工程|Manage project",json!(index));
        let scale=b.icon_scale(&menu);
        b.k.icon_scaled("itemMenu",more,17.,scale,b.t.muted,b.opacity);
        if access::listening(){
            b.name(&menu,&format!("{} {}",self.text("管理|Manage"),title),access::Kind::Button);
        }
    }
}

fn flat_item(b:&mut Board,r:R,id:&str,label:&str,tip:&str,choice:Option<bool>)->(u32,u32){
    b.hit(r,id,tip,Value::Null);
    b.name(id,label,if choice.is_some(){access::Kind::Choice}else{access::Kind::Button});
    if let Some(hit)=b.hits.last_mut().filter(|h|h.id==id){hit.checked=choice==Some(true)}
    let (over,press,on)=b.anim(id,choice);
    let hot=if b.focus==id{1.}else{over};
    if hot>0. || press>0. {
        b.k.button_fill(r.pad(2.),b.t.text,b.opacity*(0.055*hot+0.04*press));
    }
    let label=blend_rgb(b.t.text,b.t.blue,on);
    let icon=blend_rgb(blend_rgb(b.t.muted,b.t.text,hot),b.t.blue,on);
    (label,icon)
}

fn nav_item(b:&mut Board,r:R,id:&str,glyph:&'static str,label:&str,tip:&str,active:bool){
    let (fg,tint)=flat_item(b,r,id,label,tip,id.starts_with("history_filter:").then_some(active));
    let icon = R(r.0+11.,r.1,19.,r.3);
    let scale=b.icon_scale(id);
    b.k.icon_scaled(glyph,icon,18.,scale,tint,b.opacity);
    b.txt(R(r.0+39.,r.1,r.2-43.,r.3),label,13.,active,0,fg);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::raster::{Raster, isolated};

    #[test]
    fn project_home_grid_list_search_sort_and_empty_state() {
        let mut ui=isolated("project-home");
        ui.start_toolbar();
        ui.lobby.expanded=true;
        ui.effects=false;
        ui.prefs["theme"]=json!("dark");
        ui.prefs["language"]=json!("zh");
        let draw=|ui:&mut Ui,name:&str,w:u32,h:u32|{
            ui.resize(w,h,1.);
            let pixels=Raster::new(w,h).ink_frame(1., |ink|{ ui.draw(ink,false); });
            assert!(ui.hits.iter().all(|h|!matches!(h.id.as_str(),"demo"|"microphone"|"camera"|"speakers"|"source"|"capture_fps")));
            for id in ["settings","feedback","open","collapse_toolbar","history_sort","history_grid","history_list","history_filter:4"]{
                let r=ui.hits.iter().find(|h|h.id==id).unwrap().r;
                assert_eq!(ui.hit(r.x(),r.y()).unwrap().id,id);
            }
            if matches!(name, "grid" | "light-zh" | "list") {
                let theme = Theme::new(ui.light());
                let active=ui.hits.iter().find(|h|h.id=="history_filter:0").unwrap().r;
                assert!(active.3>=28.);
                pixels.near(active.0+4.,active.y(),theme.blue,255);
                pixels.near(active.right()-16.,active.y(),theme.base,255);
                let entry=ui.hits.iter().find(|h|h.id=="recent:1").unwrap().r;
                pixels.near(entry.right()-44.,entry.bottom()-9.,theme.base,255);
                let menu=ui.hits.iter().find(|h|h.id=="more:1").unwrap().r;
                assert_eq!(ui.hit(menu.x(),menu.y()).unwrap().id,"more:1");
            }
            if let Some(dir)=std::env::var_os("MIO_PROJECTS_PROOF"){
                let bytes=unsafe{std::slice::from_raw_parts(pixels.data.as_ptr().cast(),pixels.data.len()*4)};
                crate::verify::observe::save(&std::path::PathBuf::from(dir).join(format!("home-{name}.png")),
                    bytes,w as usize,h as usize,w as usize*4).unwrap();
            }
        };
        draw(&mut ui,"empty",912,520);
        assert!(!ui.hits.iter().any(|h|h.id.starts_with("recent:")));
        let bytes=std::fs::read(ui.host.home.join("Wallpapers/Midnight.jpg")).unwrap();
        for (i,title) in [
            "Recorduo 功能介绍","产品交互演示","剪辑教程 · 第一节",
            "设计评审","应用发布预告","新手入门",
        ].into_iter().enumerate(){
            let path=format!("fixture-{i}");
            ui.lobby.covers.insert(path.clone(),Picture::read(&bytes,384).unwrap());
            ui.lobby.cover_plan.details.insert(path.clone(),Some(format!("0{i}:15.20   ·   2560 × 1600")));
            ui.lobby.entries.push(json!({"title":title,"name":title,"path":path,"recentIndex":i,"pinned":i==1,
                "modifiedLocal":[2026,12,20-i,12,14+i],"modified":10-i}));
        }
        draw(&mut ui,"grid",992,656);
        if let Some(dir)=std::env::var_os("MIO_PROJECTS_PROOF") {
            let surface=Raster::new(992,656);
            ui.effects=true;
            for frame in 0..168 {
                match frame {
                    15 | 100 => ui.run_action("history_list",Value::Null),
                    58 | 109 => ui.run_action("history_grid",Value::Null),
                    _=>{}
                }
                let pixels=surface.ink_frame(1.,|ink|{
                    ui.animation=true;
                    ui.last=Instant::now()-Duration::from_secs_f32(1./60.);
                    ui.draw(ink,false);
                });
                let bytes=unsafe{std::slice::from_raw_parts(pixels.data.as_ptr().cast(),pixels.data.len()*4)};
                crate::verify::observe::save(&std::path::PathBuf::from(&dir).join(format!("views-{frame:03}.png")),
                    bytes,992,656,992*4).unwrap();
            }
            ui.effects=false;
        }
        ui.prefs["theme"]=json!("light");
        draw(&mut ui,"light-zh",912,520);
        for &(code,_) in &locale::LANGUAGES[2..] {
            ui.prefs["language"]=json!(code);
            draw(&mut ui,&format!("light-{code}"),840,480);
            let tip=&ui.hits.iter().find(|h|h.id=="open").unwrap().tip;
            assert_eq!(tip,ui.text("打开工程或视频|Open project or video"));
        }
        ui.prefs["language"]=json!("zh");
        ui.prefs["theme"]=json!("dark");
        assert_eq!(ui.library_layout().0[0],1);
        assert_eq!(ui.library_layout().1,3);
        ui.run_action("history_filter:3",Value::Null);
        assert_eq!(ui.library_layout().0,vec![1]);
        ui.run_action("history_filter:0",Value::Null);
        ui.run_action("history_list",Value::Null);
        draw(&mut ui,"list",912,520);
        assert_eq!(ui.library_layout().1,1);
        ui.run_action("history_pins", Value::Null);
        ui.run_action("history_order",json!(1));
        ui.run_action("history_reverse",Value::Null);
        assert_eq!(ui.library_layout().0[0],5);
        ui.lobby.search="教程".into();
        assert_eq!(ui.library_layout().0,vec![2]);
        ui.prefs["theme"]=json!("light");
        ui.prefs["language"]=json!("en");
        draw(&mut ui,"search",840,480);
        assert!(ui.hits.iter().any(|h|h.id=="recent:2"));
        ui.shutdown();
    }
}
