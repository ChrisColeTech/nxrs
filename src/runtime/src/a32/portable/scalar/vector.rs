//! VFP and Advanced SIMD share the same 64 words (D16..31 have no S aliases).
use super::{reg,Error,Memory,State};
use super::super::memory::{load,store};
mod fp;

fn words(s: &mut State, mem: &mut impl Memory, start: u32, first: usize, count: usize, read: bool, word:u32) -> Result<(),Error> {
    if count == 0 || first+count>64 { return Err(Error::Unsupported { pc:s.r[15],word }); }
    start.checked_add(count as u32*4-1).ok_or(Error::Memory{address:start,write:!read})?;
    for (i,x) in s.q.as_flattened_mut()[first..first+count].iter_mut().enumerate() {
        let a = start + i as u32*4;
        if read { *x = u32::from_le_bytes(load(mem,a)?); } else { store(mem,a,x.to_le_bytes())?; }
    }
    Ok(())
}

fn dreg(s:&State,i:usize) -> u64 {
    let r = s.q.as_flattened();
    r[i*2] as u64 | (r[i*2+1] as u64)<<32
}

fn put(s:&mut State,i:usize,v:u64) {
    let r = s.q.as_flattened_mut();
    r[i*2] = v as u32;
    r[i*2+1] = (v>>32) as u32;
}

pub(super) fn neon(s:&mut State,mem:&mut impl Memory,word:u32) -> Result<(),Error> {
    let err = Error::Unsupported {pc:s.r[15],word};
    let w = word as usize;
    let d = (w>>12&15) | (w>>18&16);
    let n = w>>16&15;
    let m = w&15;
    let op = w>>8&15;
    let count = 1+(w>>6&1);
    if w>>24 == 0xf4 {
        if n==15 || w&0x900000!=0 { return Err(err); }
        let regs = match op { 7=>1,10=>2,6=>3,2=>4,_=>return Err(err) };
        let a = s.r[n];
        words(s,mem,a,2*d,2*regs,w&0x200000!=0,word)?;
        s.r[n] = a.wrapping_add(match m {15=>0,13=>8*regs as u32,_=>s.r[m]});
        return Ok(());
    }
    if count==2 && d&1!=0 { return Err(err); }
    if w & 0xb80090 == 0x800010 {
        let imm = ((w>>17&128) | (w>>12&112) | m) as u64;
        let inv = w&32!=0;
        let twice = |v:u64| v | v<<32;
        let val = match op {
            0..=7 => twice(imm << ((op/2)*8)),
            8..=11 => (imm << ((op/2-4)*8))*0x0001000100010001,
            12 => twice(imm<<8 | 255),
            13 => twice(imm<<16 | 65535),
            14 if !inv => imm*0x0101010101010101,
            14 => (0..8).filter(|i|imm&(1<<i)!=0).map(|i|255u64<<(i*8)).sum(),
            15 if !inv => twice(fp::immediate(imm,false)),
            _ => return Err(err),
        };
        for i in d..d+count {
            let v = if op<12 && op&1!=0 {
                if inv { dreg(s,i)&!val } else { dreg(s,i)|val }
            } else if inv && op!=14 { !val } else { val };
            put(s,i,v);
        }
        return Ok(());
    }
    let (n,m) = (n | (w>>3&16),m | (w>>1&16));
    if w & 0x800000 != 0 || count==2 && (n|m)&1!=0 { return Err(err); }
    let kind = w>>20&3;
    let u = w>>24&1;
    for i in 0..count {
        let (a,b,c) = (dreg(s,n+i),dreg(s,m+i),dreg(s,d+i));
        let v = match (op,w>>4&1) {
            (1,1) => match u*4+kind {
                0=>a&b,1=>a&!b,2=>a|b,3=>a|!b,4=>a^b,5=>(a&c)|(b&!c),6=>(a&b)|(c&!b),_=>(a&!b)|(c&b),
            },
            (8,0) => {
                let bits = 8<<kind;
                let mask = u64::MAX>>(64-bits);
                let mut v = 0;
                for j in (0..64).step_by(bits) {
                    let (x,y) = (a>>j,b>>j);
                    let sum = if u==0 {x.wrapping_add(y)} else {x.wrapping_sub(y)};
                    v |= (sum&mask)<<j;
                }
                v
            }
            _=>return Err(err),
        };
        put(s,d+i,v);
    }
    Ok(())
}

pub(super) fn vfp(s:&mut State,mem:&mut impl Memory,word:u32) -> Result<(),Error> {
    let err = Error::Unsupported {pc:s.r[15],word};
    let w = word as usize & 0x0fffffff;
    let (d,n,m) = (w>>12&15,w>>16&15,w&15);
    let double = w&256!=0;
    let read = w&0x100000!=0;
    if w & 0xfe000d0 == 0xc400010 {
        let i = if double { 2*(m | (w>>1&16)) } else { 2*m+(w>>5&1) };
        if d==15 || n==15 || i>=63 {return Err(err);}
        let r = s.q.as_flattened_mut();
        if read {s.r[d]=r[i];s.r[n]=r[i+1];} else {r[i]=s.r[d];r[i+1]=s.r[n];}
    } else if w>>25==6 {
        let (pre,up,wb) = (w&0x1000000!=0,w&0x800000!=0,w&0x200000!=0);
        let single = pre && !wb;
        let first = if double { 2*(d | (w>>18&16)) } else { 2*d+(w>>22&1) };
        let count = if single {1+double as usize} else {w&255};
        if wb && n==15 || !single && (pre==up || double && count%2!=0) {return Err(err);}
        let base = reg(s,n);
        let offset = (word&255)*4;
        let end = if up {base.wrapping_add(offset)} else {base.wrapping_sub(offset)};
        words(s,mem,if up && !single {base} else {end},first,count,read,word)?;
        if wb {s.r[n]=end;}
    } else if w&16==0 {
        return fp::execute(s,word);
    } else if w & 0x0fef0fff == 0x0ee10a10 {
        if !read {s.fpscr=reg(s,d);}
        else if d==15 {
            s.n=s.fpscr>>31!=0;s.z=s.fpscr>>30&1!=0;s.c=s.fpscr>>29&1!=0;s.v=s.fpscr>>28&1!=0;
        } else {s.r[d]=s.fpscr;}
    } else if w & 0x0fe00f7f == 0x0e000a10 && d!=15 {
        let v = &mut s.q.as_flattened_mut()[2*n+(w>>7&1)];
        if read {s.r[d]=*v;} else {*v=s.r[d];}
    } else if double && d!=15 && w&15==0 {
        let v = n | (w>>3&16);
        if !read && w&0x800000!=0 {
            let x = s.r[d];
            let val = match (w>>22&1,w>>5&3) {
                (0,0)=>x,(0,1)=>(x&65535)*65537,(1,0)=>(x&255)*0x01010101,_=>return Err(err)
            };
            let count = if w&0x200000==0 {2} else {4};
            if count==4 && v&1!=0 {return Err(err);}
            s.q.as_flattened_mut()[2*v..2*v+count].fill(val);
        } else {
            let (x,y) = (w>>21&3,w>>5&3);
            let (bits,index) = if x>=2 {(8,(x&1)*4+y)} else if y&1!=0 {(16,x*2+y/2)}
                else if y==0 {(32,x)} else {return Err(err)};
            let mask = u64::MAX>>(64-bits);
            let off = bits*index;
            let old = dreg(s,v);
            if read {
                let x = ((old>>off)&mask) as u32;
                s.r[d]=if w&0x800000!=0 {x} else {((x<<(32-bits)) as i32>>(32-bits)) as u32};
            } else {put(s,v,(old&!(mask<<off))|((s.r[d] as u64&mask)<<off));}
        }
    } else {return Err(err);}
    Ok(())
}
