use crate::binding::BindGroupLayout;
use crate::shader::BindingSpec;
use crate::table::TableCapacity;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, PartialEq, Eq, Hash)]
struct LayoutKey {
    specs: Vec<BindingSpec>,
    graphics: bool,
    tables: Option<TableCapacity>,
}

#[derive(Default)]
pub(crate) struct Cache {
    shaders: Mutex<HashMap<(usize, usize), wgpu::ShaderModule>>,
    layouts: Mutex<HashMap<LayoutKey, Arc<BindGroupLayout>>>,
}

impl Cache {
    pub(crate) fn shader(
        &self,
        device: &wgpu::Device,
        label: &'static str,
        source: &'static str,
    ) -> wgpu::ShaderModule {
        let key = (source.as_ptr() as usize, source.len());
        self.shaders
            .lock()
            .expect("a shader module cache is never poisoned")
            .entry(key)
            .or_insert_with(|| {
                device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(label),
                    source: wgpu::ShaderSource::Wgsl(source.into()),
                })
            })
            .clone()
    }

    pub(crate) fn layout(
        &self,
        specs: Vec<BindingSpec>,
        graphics: bool,
        tables: Option<TableCapacity>,
        build: impl FnOnce(&[BindingSpec]) -> wgpu::BindGroupLayout,
    ) -> Arc<BindGroupLayout> {
        let key = LayoutKey {
            specs,
            graphics,
            tables,
        };
        let mut layouts = self
            .layouts
            .lock()
            .expect("a bind group layout cache is never poisoned");
        if let Some(layout) = layouts.get(&key) {
            return Arc::clone(layout);
        }
        let native = build(&key.specs);
        let layout = Arc::new(BindGroupLayout::new(native, key.specs.clone()));
        layouts.insert(key, Arc::clone(&layout));
        layout
    }
}
