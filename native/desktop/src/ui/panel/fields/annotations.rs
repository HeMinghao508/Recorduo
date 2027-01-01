use super::*;

// A bounded estimate for the unfolded text field. The native EDIT handles
// final line breaking, selection, scrolling and IME composition.
fn text_height(text:&str,width:f32)->f32{
    let mut lines=1;let mut used=0.;
    for c in text.chars(){
        if c=='\r'{continue}
        let advance=if c.is_ascii(){7.}else{13.};
        if c=='\n'||used+advance>width{
            lines+=1;used=0.;
            if lines>=7{break}
        }
        if c!='\n'{used+=advance}
    }
    (12.+20.*lines as f32).clamp(63.,152.)
}
impl Fields<'_,'_>{
    pub(in crate::ui::panel) fn annotation_panel(&mut self,selected:bool){
        let creating=self.ui.pop.dialog=="input"&&self.ui.pop.action=="mark_text";
        if creating{
            self.heading("文字|Text");
            self.mark_text(&self.ui.pop.input);
            self.note("Ctrl + Enter 确定，Esc 取消。|Ctrl + Enter to apply. Esc to cancel.");
            let r=self.line(28.);
            self.b.btn(R(r.right()-144.,r.1,68.,28.),"cancel","取消|Cancel",1);
            self.b.btn(R(r.right()-68.,r.1,68.,28.),"ok","确定|OK",2);
            return
        }
        if selected{self.mark();return}
        let tool=self.ui.screen.tool.as_str();
        if let Some((_,name))=TOOLS.iter().find(|(k,_)|*k==tool){
            let r=self.line(31.);
            self.b.txt(R(r.0,r.1,r.2-75.,r.3),name,13.,true,0,self.b.t.bright);
            self.b.btn(R(r.right()-70.,r.1,70.,28.),"clear","取消|Cancel",1);
            self.note("单击放置，拖动绘制，按 Esc 取消。|Click or drag to draw. Esc cancels.");
            if matches!(tool,"rect"|"ellipse"|"dashed"|"blur"){
                self.note("按住 Shift 绘制正方形或正圆。|Hold Shift for a square or circle.")
            }
            return
        }
        for group in TOOLS.chunks(3){
            let row=self.line(29.);
            let w=(row.2+4.)/3.;
            for (i,(name,label)) in group.iter().enumerate(){
                let id=format!("tool:{name}");
                self.b.button(R(row.0+i as f32*w,row.1,w-4.,row.3),&id,label,1,&self.ui.shortcut_tip(label,&id),Value::Null);
            }
        }
        self.separator();
        self.note("点击文字即可在画面中心输入。聚光灯和玻璃放大可直接添加，其他工具在预览中绘制。|Click Text to type in the center. Click Spotlight or Glass Loupe to insert. Draw other marks in the preview.");
    }
    pub(super) fn mark_text(&mut self,original:&str){
        let active=self.ui.annotation_input();
        let text=if active{&self.ui.pop.input}else{original};
        let h=text_height(text,(self.w-20.).max(1.));
        let r=self.line(h);
        let b=&mut self.b;
        let (hover,_,_)=b.anim("edit_text",None);
        let edge=if active||b.focus=="edit_text"{b.t.selected}else{blend_rgb(b.t.edge,b.t.dim,hover*0.6)};
        b.k.surface(r,7.,Some(b.t.field),Some(edge),b.opacity);
        b.hit(r,"edit_text","",Value::Null);
        b.name("edit_text","编辑文字|Edit text",crate::ui::access::Kind::Button);
        if active{return}
        let inner=crate::ui::metrics::edit_content(r,"edit_mark");
        // User-entered vertical bars are text, never localization delimiters.
        for (i,line) in text.lines().take((inner.3/18.)as usize).enumerate(){
            let _=b.k.text(line,R(inner.0,inner.1+i as f32*18.,inner.2,18.),13.,false,0,b.t.text,b.opacity);
        }
    }
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn inspector_text_height_counts_crlf_and_stays_bounded(){
        assert_eq!(text_height("",270.),63.);
        assert_eq!(text_height("a\r\nb\r\nc",270.),72.);
        assert_eq!(text_height("甲乙丙丁戊",26.),72.);
        assert_eq!(text_height(&"a\n".repeat(30000),240.),152.);
    }
    #[test]fn all_nine_tools_match_shortcut_order_and_the_preview_menu(){
        let tools=TOOLS.map(|(id,_)|id);
        assert_eq!(tools,["text","arrow","line","rect","ellipse","dashed","blur","spotlight","loupe"]);
        let keys=crate::ui::actions::KEYS.iter().filter_map(|(id,_,_)|id.strip_prefix("tool:")).collect::<Vec<_>>();
        assert_eq!(tools.as_slice(),keys.as_slice());
    }
}
