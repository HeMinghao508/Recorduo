use super::*;

pub(super) fn seconds(t:u64)->String{
    if t>=3600{format!("{:02}:{:02}:{:02}",t/3600,t/60%60,t%60)}
    else{format!("{:02}:{:02}",t/60,t%60)}
}
pub(super) fn frames(time:f64,rate:f64)->String{
    let hz=if (1.0..=240.0).contains(&rate){rate}else{30.};
    let n=(time.max(0.)*hz).round_ties_even();
    let whole=(n/hz+1e-7).floor();
    let frame=(n-(whole*hz-1e-7).ceil()).max(0.)as u64;
    format!("{}:{frame:02}",seconds(whole as u64))
}
pub(super) const SYMBOL:[&str;5]=["\u{e8b2}","\u{e8a3}","\u{e7f0}","\u{e70f}","\u{e8d6}"];
pub(super) fn accent(b:&Board,k:usize)->u32{
    if b.t.dark{[0x82a5ff,0xad98ff,0x9fccff,0xff9abd,0x58d9b0][k]}
    else{[0x1845d8,0x4a27d5,0x184d94,0x9a2251,0x136457][k]}
}
pub(super) fn concise(v:f64)->String{
    format!("{v:.2}").trim_end_matches('0').trim_end_matches('.').into()
}
fn number(lane:usize,c:&Value)->String{
    if lane==0 {format!("{}×",concise(num(&c["speed"])))}
    else{let title=strv(&c["label"]).split(" · ").next().unwrap_or("");
        title.trim_end_matches('×').parse().map(|v|format!("{}×",concise(v))).unwrap_or_else(|_|title.into())}
}
fn one_line(s:&str)->String{
    s.replace("\r\n"," ").replace(['\r','\n','\u{c}','\u{85}','\u{2028}','\u{2029}']," ")
}
fn named(k:usize,c:&Value,lang:Locale)->String{
    let title=strv(&c["label"]);
    if k==3&&c["text"].is_string(){return one_line(strv(&c["text"]))}
    if k==3 {
        let key=match title{
            "文字"=>"文字|Text","箭头"=>"箭头|Arrow","线条"=>"线条|Line","椭圆"=>"椭圆|Ellipse",
            "矩形"=>"矩形|Rectangle","虚线框"=>"虚线框|Dashed","聚光灯"=>"聚光灯|Spotlight",
            "玻璃放大"=>"玻璃放大|Glass loupe","局部放大"=>"局部放大|Magnify","模糊"=>"模糊|Blur",
            _=>return one_line(title),
        };
        return lang.text(key).into()
    }
    one_line(title)
}
fn metadata(k: usize, c: &Value, value: &str, duration: f64, lang: Locale) -> (String, String) {
    if k == 0 {
        let d = if duration >= 60. { seconds(duration as u64) } else { format!("{}s", concise(duration)) };
        (format!("{d}   ·   {value}"), format!("{d}   \u{ec49} {value}"))
    } else {
        let auto = strv(&c["label"]).ends_with("自动");
        let mode = tr(if auto { "自动|Auto" } else { "手动|Manual" }, lang);
        let icon = if auto { "\u{e962}" } else { "\u{e70f}" };
        (format!("{value}   ·   {mode}"), format!("\u{e721} {value}   {icon} {mode}"))
    }
}

// Use the side insets for the transition. The original fit threshold still
// gives a fully opaque label. Reversing the drag retraces the same positions.
fn reveal(space: f32, needed: f32, band: f32) -> f32 {
    if space >= needed {
        return 1.;
    }
    if band <= 0. {
        return 0.;
    }
    let t = (1. + (space - needed) / band).max(0.);
    t * t * (3. - 2. * t)
}

#[derive(Clone, Copy, Default)]
struct Line<'a> {
    text: &'a str,
    size: f32,
    width: f32,
}

impl<'a> Line<'a> {
    fn draw(self, ink: &Ink, r: R, color: u32, alpha: f32) {
        if !self.text.chars().any(|c| matches!(c, '\u{e000}'..='\u{f8ff}')) {
            let _ = ink.text(self.text, r, self.size, false, 1, color, alpha);
            return;
        }
        for (word, offset) in self.fields(ink) {
            field(ink, word, r.x() + offset, r.y(), self.size, color, alpha);
        }
    }

    // Only the short, app-authored metadata contains these space-separated
    // fields. User text always goes to DirectWrite intact.
    fn fields(self, ink: &Ink) -> impl Iterator<Item = (&'a str, f32)> {
        let mut start = 0;
        self.text.split(' ').filter_map(move |word| {
            let end = start + word.len();
            start = end + 1;
            if word.is_empty() {
                return None;
            }
            let right = ink.text_width(&self.text[..end], self.size, false);
            let x = right - (self.width + ink.text_width(word, self.size, false)) * 0.5;
            Some((word, x))
        })
    }
}

// Keep the original advance and center for both static and moving fields.
fn field(ink: &Ink, text: &str, x: f32, y: f32, size: f32, color: u32, alpha: f32) {
    if let Some(code @ '\u{e000}'..='\u{f8ff}') = text.chars().next()
        && code.len_utf8() == text.len()
        && let Some(id) = crate::ui::icons::glyph(code)
    {
        ink.icon(id, R(x, y, 0., 0.), size + 2., color, alpha);
    } else {
        let w = ink.text_width(text, size, false) + 2.;
        let _ = ink.text(text, R(x - w * 0.5, y - 9., w, 18.), size, false, 1, color, alpha);
    }
}

// Move shared fields once (especially the multiplier). Make room before
// introducing new fields, so a glyph never has to slide through a trim grip.
fn transition(ink: &Ink, r: R, old: Line, new: Line, t: f32, alpha: f32) {
    let slide = reveal(t, 0.77, 0.58);
    let draw = |text: &str, x: f32, size: f32, opacity: f32| {
        if opacity <= 0. {
            return;
        }
        field(ink, text, r.x() + x, r.y() + 1.5 * (1. - opacity), size, 0xffffff, alpha * opacity);
    };
    let mut incoming: Vec<_> = new.fields(ink).collect();
    for (word, x) in old.fields(ink) {
        if let Some(i) = incoming.iter().position(|&(s, _)| s == word) {
            let (_, target) = incoming.swap_remove(i);
            draw(word, x + (target - x) * slide, old.size + (new.size - old.size) * slide, 1.);
        } else {
            draw(word, x, old.size, 1. - reveal(t, 0.44, 0.44));
        }
    }
    for (word, x) in incoming {
        draw(word, x, new.size, reveal(t, 1., 0.47));
    }
}

// Only the two adjacent levels participate. Localized strings can change
// their width order, so prefer the most informative option that fits.
fn levels<'a>(ink: &Ink, space: f32, band: f32, options: &[(&'a str, f32)]) -> (Line<'a>, Line<'a>, f32) {
    let mut next = Line::default();
    for &(text, size) in options.iter().rev() {
        if text.is_empty() {
            continue;
        }
        let width = ink.text_width(text, size, false);
        let line = Line { text, size, width };
        if width <= space {
            if next.text.is_empty() {
                return (line, line, 1.);
            }
            let t = reveal(space, next.width, band.min(next.width - width));
            return if t == 0. { (line, line, 1.) } else { (line, next, t) };
        }
        if width < space + band && (next.text.is_empty() || width < next.width) {
            next = line
        }
    }
    let t = if next.text.is_empty() { 0. } else { reveal(space, next.width, band) };
    (Line::default(), next, t)
}

fn plate(ink: &Ink, k: usize, r: R, alpha: f32) {
    let (color, opacity) = if k == 0 { (0x1845d8, 235.) } else { (0x11483f, 226.) };
    ink.rect(R(r.0 - 5., r.1, r.2 + 10., 18.), color, opacity / 255. * alpha, 5.)
}

// Preserve shaping (including emoji and combining marks). Reveal the end of
// a long label through a soft edge, without building a substring per frame.
fn named_label(b: &Board, text: &str, area: R, space: f32, backing: bool, alpha: f32) {
    let ink = b.k;
    let natural = ink.text_width(text, 12., false);
    let animated = b.dt < 1.;
    let fade = if animated { reveal(space, 25., 14.) } else { 1. };
    if fade == 0. || natural == 0. {
        return;
    }
    let mut r = area.center(natural.min(space), 18.);
    r.1 += 2. * (1. - fade);
    let alpha = alpha * fade;
    if backing {
        plate(ink, 4, r, alpha)
    }
    if !animated || natural <= space || natural > 4096. {
        let _ = ink.text(text, r, 12., false, 1, 0xffffff, alpha);
        return;
    }
    let dots = 1. - reveal(space, natural, 16.);
    let end = r.right() - 12. * dots;
    let layout = R(r.0, r.1, natural, 18.);
    let mut left = r.0;
    for (offset, weight) in [(9., 1.), (6., 0.8), (3., 0.5), (0., 0.2)] {
        let right = end - offset * dots;
        if right <= left {
            continue;
        }
        ink.clip(R(left, r.1, right - left, 18.));
        let _ = ink.text(text, layout, 12., false, 0, 0xffffff, alpha * weight);
        ink.pop();
        left = right;
    }
    let _ = ink.text("…", R(r.right() - 12., r.1, 12., 18.), 12., false, 1, 0xffffff, alpha * dots);
}

pub(super) fn clip_label(
    b: &Board,
    k: usize,
    i: usize,
    c: &Value,
    area: R,
    duration: f64,
    backing: bool,
    alpha: f32,
) {
    let space = (area.2 - if backing { 30. } else { 20. }).min(4096.);
    if space < 11. || area.3 < 16. || alpha <= 0. {
        return;
    }
    if k >= 2 {
        return named_label(b, &named(k, c, b.lang), area, space, backing, alpha);
    }
    let ink = b.k;
    let band: f32 = if b.dt < 1. { 12. } else { 0. };
    let value = number(k, c);
    let minimum = ink.text_width(&value, 12., false);
    let visible = reveal(space, minimum, band.min(minimum - 11.));
    if visible == 0. {
        return;
    }
    let alpha = alpha * visible;
    let (detail, illustrated) = metadata(k, c, &value, duration, b.lang);
    let name = format!("{} {}", tr(if k == 0 { "片段|Clip" } else { "镜头|Zoom" }, b.lang), i + 1);
    let stacked = !backing && area.3 >= 35.;
    let badge = stacked && k == 1;
    let title = if badge { name } else { format!("{}  {name}", SYMBOL[k]) };
    let camera = c["webcam"]["Layout"]
        .as_str()
        .and_then(|mode| crate::ui::panel::CLIP_CAMERA_MODES.iter().find(|(key, _)| *key == mode))
        .filter(|_| k == 0)
        .map(|(_, label)| tr(label, b.lang))
        .unwrap_or("");
    let extended = if camera.is_empty() { String::new() } else { format!("{title} · {camera}") };
    let inline = |s: &str| if stacked || s.is_empty() { String::new() } else { format!("{s}    {detail}") };
    let (base, mode, full) = (inline(&title), inline(camera), inline(&extended));
    let mut cy = area.y() + 1.5 * (1. - visible);
    if stacked {
        let room = space - if badge { 16. } else { 0. };
        let (old, new, t) = levels(ink, room, band, &[(&title, 11.5), (camera, 11.5), (&extended, 11.5)]);
        let opened = if old.text.is_empty() { t } else { 1. };
        cy += 8. * opened;
        let mut r = area.center(new.width, 18.);
        r.1 -= 8. + 2. * (1. - opened);
        if t < 1. && !old.text.is_empty() {
            transition(ink, r, old, new, t, alpha)
        } else if opened > 0. {
            let a = alpha * opened;
            if badge {
                r.0 += 8.;
                let icon = R((r.0 - 16.).round_ties_even(), r.y().round_ties_even() - 5.5, 11., 11.);
                ink.edge(icon, 0xdbd6ff, a, 2., 1.1);
                ink.icon("timelinePointer", icon, 11., 0xdbd6ff, a)
            }
            new.draw(ink, r, if badge { 0xdbd6ff } else { 0xffffff }, a);
        }
    }
    let (old, new, t) = levels(
        ink,
        space,
        band,
        &[(&value, 12.), (&detail, 12.), (&illustrated, 12.), (&base, 11.5), (&mode, 11.5), (&full, 11.5)],
    );
    let opening = if old.text.is_empty() { 1. } else { reveal(t, 0.72, 0.53) };
    let width = old.width + (new.width - old.width) * opening;
    let r = R(area.x() - width * 0.5, cy - 9., width, 18.);
    if backing {
        plate(ink, k, r, alpha)
    }
    if t == 1. || old.text.is_empty() {
        new.draw(ink, r, 0xffffff, alpha);
    } else {
        transition(ink, r, old, new, t, alpha);
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn timecode_does_not_roll_to_an_extra_frame_at_fractional_rates(){
        for hz in [24000./1001.,30000./1001.,60000./1001.,60.,120.]{
            for second in [0.,1.,2.,60.,3599.,3600.,36000.]{
                let i=(second*hz-1e-7_f64).ceil();
                assert_eq!(frames(i/hz,hz),format!("{}:00",seconds(second as u64)));
                if i>0.{assert!(frames((i-1.)/hz,hz).starts_with(&seconds(second as u64-1)))}
            }
        }
        assert_eq!(frames(3600.2,30.),"01:00:00:06");
    }
    #[test]fn narrow_labels_keep_zoom_and_retimed_video_speed(){
        let c=json!({"label":"1.8× · 自动","speed":0.75,"text":"A"});
        assert_eq!(number(0,&c),"0.75×");
        let zoom=number(1,&c);
        assert_eq!(zoom,"1.8×");
        assert!(metadata(1,&c,&zoom,2.,true.into()).1.contains("Auto"));
        assert_eq!(reveal(34.,35.,0.),0.);
        assert_eq!(reveal(40.,35.,12.),1.);
        assert_eq!(named(3,&c,false.into()),"A");
        assert_eq!(named(2,&json!({"label":"One|Two\nThree"}),true.into()),"One|Two Three");
    }
}
