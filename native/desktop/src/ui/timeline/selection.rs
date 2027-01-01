use super::*;

pub(super) fn span(doc:&Value,l:usize,i:usize)->Option<&Value>{
    if l==0{return doc["clips"].get(i)}
    array(&doc["layers"]).iter().find(|v|lane(v)==l&&v["index"]==i)
}
pub(super) fn choose(doc:&Value,ids:&mut Vec<(usize,usize)>,l:usize,i:usize,ctrl:bool,shift:bool){
        let target=(l,i);
        if ctrl&&ids.contains(&target){ids.retain(|id|*id!=target);return}
        let anchor=ids.last().copied().filter(|(a,_)|*a==l);
        let mut add=vec![];
        if shift&&let Some((_,j))=anchor&&let(Some(a),Some(b))=(span(doc,l,j),span(doc,l,i)){
            let (u,v)=(num(&a["start"]),num(&b["start"]));
            for(k,c)in array(&doc[if l==0{"clips"}else{"layers"}]).iter().enumerate(){
                if l!=0&&lane(c)!=l{continue}
                if (u.min(v)..=u.max(v)).contains(&num(&c["start"])){
                    add.push((l,if l==0{k}else{num(&c["index"])as usize}))
                }
            }
        }
        ids.retain(|(lane,_)|(*lane==0)==(l==0));
        if !add.is_empty(){
            // Extend from the last click and keep the existing additive set.
            // The new target remains last for Q/W and cut navigation.
            let mut unique=ids.iter().copied().collect::<std::collections::HashSet<_>>();
            ids.extend(add.into_iter().filter(|id|*id!=target&&unique.insert(*id)));
            ids.retain(|id|*id!=target);
        }else if !ctrl{ids.clear()}
        ids.push(target)
}
pub(in crate::ui) fn grip(x:f32,left:f32,right:f32)->&'static str{
    let edge=((right-left)*0.25).clamp(0.,8.);
    if (x-left).abs()<edge{"left"}else if (x-right).abs()<edge{"right"}else{"body"}
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn multi_select_ranges_keep_reverse_target_last_and_exclude_video(){
        let doc=json!({"clips":[{"start":0.},{"start":4.}],"layers":[
            {"kind":"mark","start":1.,"index":0},{"kind":"caption","start":2.,"index":0},
            {"kind":"mark","start":4.,"index":1},{"kind":"mark","start":4.,"index":2},
            {"kind":"mark","start":9.,"index":3}
        ]});
        let mut ids=vec![];
        choose(&doc,&mut ids,3,3,false,false);choose(&doc,&mut ids,3,0,false,true);
        assert_eq!(ids,[(3,3),(3,1),(3,2),(3,0)]);
        choose(&doc,&mut ids,2,0,true,false);
        assert_eq!(ids.last(),Some(&(2,0)));
        choose(&doc,&mut ids,3,1,true,false);
        assert_eq!(ids,[(3,3),(3,2),(3,0),(2,0)]);
        choose(&doc,&mut ids,0,0,true,false);assert_eq!(ids,[(0,0)]);
        choose(&doc,&mut ids,0,1,false,true);assert_eq!(ids,[(0,0),(0,1)]);
        choose(&doc,&mut ids,3,1,true,false);assert_eq!(ids,[(3,1)]);
        choose(&doc,&mut ids,3,2,false,true);assert_eq!(ids,[(3,1),(3,2)]);
        choose(&doc,&mut ids,3,1,false,false);assert_eq!(ids,[(3,1)]);
        choose(&doc,&mut ids,3,0,true,false);
        choose(&doc,&mut ids,3,3,false,true);
        assert_eq!(ids,[(3,1),(3,0),(3,2),(3,3)]);
        choose(&doc,&mut ids,3,2,false,true);
        assert_eq!(ids,[(3,1),(3,0),(3,3),(3,2)]);
    }
    #[test]fn even_one_pixel_clips_keep_a_movable_center(){
        for width in [1.,2.,7.,31.,32.,256.,12288.]{
            let x=77.;let edge=(width*0.25_f32).min(8.);
            assert_eq!(grip(x+edge*0.99,x,x+width),"left");
            assert_eq!(grip(x+width-edge*0.99,x,x+width),"right");
            assert_eq!(grip(x+edge,x,x+width),"body");
            assert_eq!(grip(x+width-edge,x,x+width),"body");
            assert_eq!(grip(x+width*0.5,x,x+width),"body");
        }
    }
}
