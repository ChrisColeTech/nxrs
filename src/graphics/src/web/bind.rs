//! Binding rules of the web replay that need no device (`submit` applies them), host-tested like `seg`.

/// How a sampler's twin differs from it: nearest filtering, and `compare` added (`Some(true)`: as `always`) or taken
/// away (`Some(false)`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Twin {
    pub nearest: bool,
    pub compare: Option<bool>,
}

/// The twin a sampler needs for a binding WebGPU types `ty` ("comparison", "filtering", "non-filtering"); None: the
/// sampler itself fits. WebGPU refuses a sampler whose comparison differs from the binding's (WEB-W10e: MK8D's race
/// binds a sampler without depth compare where its shadow lookup compares, `Non-comparison sampler ... incompatible
/// with comparison sampler binding`, from 229 s every frame's group refused) and a filtering sampler for a texture it
/// cannot filter. A Vulkan Dref lookup through a sampler without compare is undefined (the hardware returns the
/// texel); WebGPU can only compare, so the twin compares `always` (the lookup reads as lit).
pub fn twin_for(compares: bool, ty: &str) -> Option<Twin> {
    let t = match ty {
        "comparison" => Twin { nearest: false, compare: (!compares).then_some(true) },
        "non-filtering" => Twin { nearest: true, compare: compares.then_some(false) },
        _ => Twin { nearest: false, compare: compares.then_some(false) },
    };
    (t != Twin { nearest: false, compare: None }).then_some(t)
}

/// Uniform buffers of one draw's groups 0-2 bound with a dynamic offset (WEB-W10e): the bind group is keyed without
/// their offsets, so draws that differ only by where their uniforms sit share one group (MK8D's race made ~500 new
/// bind groups a submission of ~500 draws). WebGPU guarantees 8 a pipeline layout; group 3 takes 3.
pub const DYN_UNIFORMS: usize = 5;

/// The offsets of a group's dynamic entries (`at`: their indexes in `offs`, binding order) moved out: each is set to
/// 0 (the group binds it there) and its offset returned for setBindGroup, at most `DYN_UNIFORMS`.
pub fn take_dynamic(offs: &mut [u64], at: &[usize]) -> ([u32; DYN_UNIFORMS], u8) {
    let mut out = ([0u32; DYN_UNIFORMS], 0u8);
    for &i in at.iter().take(DYN_UNIFORMS) {
        out.0[out.1 as usize] = offs[i] as u32;
        out.1 += 1;
        offs[i] = 0;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sampler_takes_the_comparison_its_binding_has() {
        // MK8D's race: no compare where the shader compares -> a twin comparing 'always'
        assert_eq!(twin_for(false, "comparison"), Some(Twin { nearest: false, compare: Some(true) }));
        assert_eq!(twin_for(true, "comparison"), None);
        // a comparing sampler where the shader samples plainly: the twin without compare
        assert_eq!(twin_for(true, "filtering"), Some(Twin { nearest: false, compare: Some(false) }));
        assert_eq!(twin_for(false, "filtering"), None);
        // a texture WebGPU cannot filter: nearest, and never comparing
        assert_eq!(twin_for(false, "non-filtering"), Some(Twin { nearest: true, compare: None }));
        assert_eq!(twin_for(true, "non-filtering"), Some(Twin { nearest: true, compare: Some(false) }));
    }

    #[test]
    fn dynamic_offsets_leave_the_group_and_two_draws_share_it() {
        // two draws: a uniform at 0x1200 / 0x3400 (dynamic) and a storage buffer at 0x100 (not)
        let mut a = [0x1200u64, 0x100];
        let mut b = [0x3400u64, 0x100];
        let da = take_dynamic(&mut a, &[0]);
        let db = take_dynamic(&mut b, &[0]);
        assert_eq!(a, b, "the group's entries are the same");
        assert_eq!(a, [0, 0x100]);
        assert_eq!((da.0[0], da.1), (0x1200, 1));
        assert_eq!((db.0[0], db.1), (0x3400, 1));
        // never more than the budget
        let mut many = [256u64; 8];
        let d = take_dynamic(&mut many, &[0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(d.1 as usize, DYN_UNIFORMS);
        assert_eq!(many[5], 256, "past the budget: left in the group");
    }
}
