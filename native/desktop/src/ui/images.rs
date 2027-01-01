pub use macstyle_ui_native::picture::Picture;

pub fn atlas(raw:&[u8])->Vec<Picture>{
    if raw.len()<12{return vec![]}
    let word=|i|u32::from_le_bytes(raw[i..i+4].try_into().unwrap());
    let(w,h,n)=(word(0),word(4),word(8));
    if !(1..=128).contains(&w)||!(1..=512).contains(&h)||!(1..=32).contains(&n)||raw.len()!=12+(4*w*h*n) as usize{return vec![]}
    raw[12..].chunks_exact((w*h*4) as usize).map(|rgba|{
        let mut bgra=rgba.to_vec();
        for pixel in bgra.chunks_exact_mut(4){pixel.swap(0,2)}
        Picture::new((w,h,bgra))
    }).collect()
}
pub fn cover(bytes:&[u8])->Option<Picture>{
    if bytes.len()<24{return None}
    let w=u32::from_le_bytes(bytes[..4].try_into().ok()?);
    let h=u32::from_le_bytes(bytes[4..8].try_into().ok()?);
    if w>4096||h>4096||w*h==0||bytes.len()!=24+(w*h*4)as usize{return None}
    Some(Picture::new((w,h,bytes[24..].to_vec())))
}
fn largest_png(ico:&[u8])->Option<&[u8]>{
    if ico.get(..4)?!=[0,0,1,0]{return None}
    let count=u16::from_le_bytes(ico.get(4..6)?.try_into().ok()?) as usize;
    let dir=ico.get(6..6+16*count)?;
    dir.chunks_exact(16).filter_map(|entry|{
        let length=u32::from_le_bytes(entry[8..12].try_into().ok()?)as usize;
        let offset=u32::from_le_bytes(entry[12..16].try_into().ok()?)as usize;
        let data=ico.get(offset..offset.checked_add(length)?)?;
        let dimension=|n:u8|if n==0{256}else{n as usize};
        data.starts_with(b"\x89PNG\r\n\x1a\n").then_some((dimension(entry[0])*dimension(entry[1]),data))
    }).max_by_key(|(size,_)|*size).map(|(_,data)|data)
}
const APP_ICON:&[u8]=include_bytes!("../../../../Program/Recorduo.ico");
pub fn logo()->Option<Picture>{
    Picture::read(largest_png(APP_ICON)?,256)
}

#[test]
fn brand_decodes_largest_ico_frame_without_relying_on_directory_order(){
    let home=std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(home.parent().unwrap()).unwrap();
    let pic=logo().unwrap();
    assert_eq!((pic.dimensions(),pic.pixels().len()),((256,256),256*256*4));
    let mut ico=APP_ICON.to_vec();
    let expected=largest_png(&ico).unwrap().to_vec();
    let count=u16::from_le_bytes(ico[4..6].try_into().unwrap())as usize;
    for i in 0..16{ico.swap(6+i,6+(count-1)*16+i)}
    assert_eq!(largest_png(&ico).unwrap(),expected);
    assert!(largest_png(&ico[..20]).is_none());
    assert!(pic.pixels().chunks_exact(4).any(|p|p[3]==255));
}

