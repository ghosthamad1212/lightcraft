use lightcraft_film_color::pipeline::UNIFORM_FLOATS;
use lightcraft_film_color::shader::WGSL;

#[test]
fn the_shader_twin_compiles_and_its_uniform_block_matches_the_cpu_layout() {
    let module = naga::front::wgsl::parse_str(WGSL).unwrap_or_else(|e| panic!("{}", e.emit_to_string(WGSL)));
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module);
    assert!(info.is_ok(), "{:?}", info.err());
    let params = module.types.iter().find(|(_, t)| t.name.as_deref() == Some("Params")).map(|(_, t)| t.inner.clone());
    let Some(naga::TypeInner::Struct { span, .. }) = params else { panic!("no Params struct") };
    assert_eq!(span as usize, UNIFORM_FLOATS * 4, "Compiled::uniforms and the shader's Params disagree");
}
