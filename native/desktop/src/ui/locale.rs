//! Language is local to a UI instance. Project content and device names are
//! data, not translation keys. Only authored bilingual labels use this table.
use super::Ui;
use std::{collections::HashMap, sync::LazyLock};

pub(super) const LANGUAGES: &[(&str,&str)] = &[
    ("zh","简体中文"), ("en","English"), ("zh-Hant","繁體中文"),
    ("ja","日本語"), ("ko","한국어"), ("es","Español"), ("fr","Français"),
];

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub(crate) struct Locale(usize);

const COUNT:usize=LANGUAGES.len()-2;
type Row = [&'static str;COUNT];
const TRANSLATIONS:&str=include_str!("locale.tsv");
static CATALOG: LazyLock<HashMap<&'static str,Row>> = LazyLock::new(||{
    TRANSLATIONS.lines().filter_map(|line|{
        let (key, values)=line.split_once('\t')?;
        let mut cells=values.split('\t');
        let row=std::array::from_fn(|_|cells.next().unwrap_or(""));
        Some((key,row))
    }).collect()
});

impl Locale {
    pub(super) fn from_code(code:&str)->Option<Self>{
        LANGUAGES.iter().position(|p|p.0==code).map(Self)
    }
    pub(super) fn code(self)->&'static str{LANGUAGES[self.0].0}
    pub(super) fn wide(self)->bool{!matches!(self.0,0|2)}
    pub(super) fn text(self,label:&str)->&str{
        let Some((zh,en))=label.split_once('|') else{return label};
        if self.0>=2 {
            if let Some(row)=CATALOG.get(label) {
                let text=row[self.0-2];
                if !text.is_empty(){return text}
            }
        }
        if self.wide(){en}else{zh}
    }
}

#[cfg(test)]
impl From<bool> for Locale {
    fn from(en:bool)->Self{Self(usize::from(en))}
}

impl Ui {
    pub(super) fn locale(&self)->Locale{
        self.prefs.get("language").and_then(|v|v.as_str()).and_then(Locale::from_code).unwrap_or_default()
    }
    pub(super) fn language(&self)->&'static str{self.locale().code()}
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn localized_labels_have_every_language_and_keep_dynamic_arguments() {
        assert_eq!(CATALOG.len(),TRANSLATIONS.lines().count());
        let slots=|s:&str|{
            let mut names=s.split('{').skip(1).map(|part|part.split_once('}').unwrap().0.to_string()).collect::<Vec<_>>();
            names.sort();
            names
        };
        for line in TRANSLATIONS.lines(){
            assert_eq!(line.split('\t').count(),COUNT+1);
            let key=line.split_once('\t').unwrap().0;
            let original=slots(key.split_once('|').unwrap().0);
            for &(code,_) in LANGUAGES{
                let lang=Locale::from_code(code).unwrap();
                let text=lang.text(key);
                assert!(!text.is_empty()&&!text.contains('|'),"{code} {key}");
                assert_eq!(slots(text),original,"{code} {key}");
                assert_eq!(lang.text("clip-設定.mp4"),"clip-設定.mp4");
            }
        }
        assert!(Locale::from_code("invalid").is_none());
    }
}
