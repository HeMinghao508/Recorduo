//! Fixed 1280×800 Tour probe. The white app inside the recording also has a
//! dark title bar. A row across that bar is distinct from an unpainted row
//! of the preview: the bright wallpaper is still present at both edges.
pub(super) fn measure(bytes:&[u8],stride:usize)->(usize,usize,usize){
    let bright=|x:usize,y:usize|{
        let k=y*stride+x*4;
        bytes[k..k+3].iter().copied().max().unwrap_or(0)>98
    };
    let columns=|x:usize|(218..360).step_by(11).filter(|&y|bright(x,y)).count()>=8;
    let left=(120..510).find(|&x|columns(x));
    let right=(510..901).rev().find(|&x|columns(x));
    let (Some(a),Some(z))=(left,right)else{return (0,0,0)};
    let center=|y:usize|(379..586).step_by(14).filter(|&x|bright(x,y)).count()>=8;
    let visible=|y:usize|{
        if center(y){return true}
        let inset=(z-a)/24;
        inset>=2&&(1..=3).all(|i|bright(a+i*inset,y)&&bright(z-i*inset,y))
    };
    let top=(106..223).find(|&y|center(y));
    let bottom=(325..623).find(|&y|!center(y)&&!center(y+1)&&!center(y+2)).map(|y|y-1);
    let (Some(t),Some(b))=(top,bottom)else{return (0,0,0)};
    let holes=(a+2..z.saturating_sub(1)).filter(|&x|!columns(x)).count()
        +(t+2..b.saturating_sub(1)).filter(|&y|!visible(y)).count();
    (z-a+1,b-t+1,holes)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn dark_source_title_is_not_a_seam_but_every_full_black_line_is(){
        const STRIDE:usize=1280*4+64;
        let mut pixels=vec![0u8;STRIDE*800];
        let paint=|bytes:&mut [u8],x:std::ops::Range<usize>,y:std::ops::Range<usize>,value:u8|{
            for row in y{bytes[row*STRIDE+4*x.start..row*STRIDE+4*x.end].fill(value)}
        };
        assert_eq!(measure(&pixels,STRIDE),(0,0,0));
        paint(&mut pixels,208..755,112..522,224);
        paint(&mut pixels,290..673,174..196,12);
        assert_eq!(measure(&pixels,STRIDE),(547,410,0));
        paint(&mut pixels,208..755,178..179,0);
        assert_eq!(measure(&pixels,STRIDE),(547,410,1));
        paint(&mut pixels,208..755,409..411,0);
        assert_eq!(measure(&pixels,STRIDE),(547,410,3));
        paint(&mut pixels,510..511,112..522,0);
        assert_eq!(measure(&pixels,STRIDE),(547,410,4));
    }
}
