//! LensInspector works on the selected clip. The shutter, timing defaults
//! and user tuning continue to belong to the project motion inspector.
use super::*;

impl Fields<'_,'_>{
    pub(in crate::ui::panel) fn lens(&mut self,index:usize){
        let s=self.s;
        let row=self.line(26.);
        self.b.txt(R(row.0,row.1,86.,row.3),&self.b.lang.text("镜头 {}|Zoom {}").replace("{}",&(index+1).to_string()),13.,true,0,self.b.t.text);
        self.b.txt(R(row.0+86.,row.1,row.2-86.,row.3),
            &format!("{}  –  {}",clock(num(&s["start"])),clock(num(&s["end"]))),12.,false,2,self.b.t.muted);
        let mode=self.segments(28.,2);
        let follow=flag(&s["follow"]);
        for (id,on,label) in [("option:zoom:follow:0",false,"手动|Manual"),("option:zoom:follow:1",true,"自动|Auto")]{
            let enabled=!on||flag(&s["canFollow"]);
            self.b.button(mode(on as usize),if enabled{id}else{""},label,if follow==on{2}else{0},label,json!(on))
        }
        self.note(if follow{"输入时对准文字，光标移出安全区后跟随。|Tracks typing and follows outside the safe area."}
            else{"暂停时拖动取景框，播放查看运镜。|Drag while paused. Play to preview."});
        self.number("缩放倍率|Magnification","scale",s,1.,crate::inspector::MAX_LENS_SCALE,0.05);
        let scale=self.ui.screen.displayed_edit().filter(|(id,_)|id=="zoom:scale")
            .map_or_else(||num(&s["scale"]),|(_,v)|*v);
        for row in [[1.25,1.5,2.,2.5],[3.,4.,6.,crate::inspector::MAX_LENS_SCALE]] {
            let segment=self.segments(28.,row.len());
            for (i,value) in row.into_iter().enumerate() {
                let label=format!("{value}×");
                let active=(scale-value).abs()<0.001;
                let id=format!("option:zoom:scale:{value}");
                let tile=segment(i);
                self.b.button(tile,&id,"",if active{2}else{0},&label,json!(value));
                let fg=blend_rgb(self.b.t.text,self.b.t.on_accent,self.b.phase(&id).2);
                self.b.txt(tile,&label,if tile.2<43.{11.}else{12.},active,1,fg);
            }
        }
        let max=num(&s["maximum"]).max(5.);
        self.number("进入时长|Zoom in","enter",s,0.04,max,0.01);
        self.number("退出时长|Zoom out","exit",s,0.04,max,0.01);
        self.action(if flag(&s["custom"]){"prop:zoom:presetTiming"}else{""},"恢复全局时长|Use global timing",1);
        self.note("进出动画可延伸至图层外，短镜头保持原速。|Short shots keep the full transition speed.");
    }
}
