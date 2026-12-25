// ressources.rs

use std::io::{BufReader, Cursor};

use wgpu::util::DeviceExt;

use crate::engine::texture::*;

use crate::core::model;

#[cfg(target_arch = "wasm32")]
fn format_url(file_name: &str) -> reqwest::Url {
    let window = web_sys::window().unwrap();
    let href = window.location().href().unwrap();
    let base = reqwest::Url::parse(&href).unwrap();
    base.join("src/assets/").unwrap().join(file_name).unwrap()
}

pub async fn load_string(file_name: &str) -> anyhow::Result<String> {
    #[cfg(target_arch = "wasm32")]
    let txt = {
        let url = format_url(file_name);
        reqwest::get(url).await?.text().await?
    };
    #[cfg(not(target_arch = "wasm32"))]
    let txt = {
        let path = std::path::Path::new(env!("OUT_DIR"))
            .join("assets")
            .join(file_name);
        std::fs::read_to_string(path)?
    };

    Ok(txt)
}

pub async fn load_binary(file_name: &str) -> anyhow::Result<Vec<u8>> {
    #[cfg(target_arch = "wasm32")]
    let data = {
        let url = format_url(file_name);
        reqwest::get(url).await?.bytes().await?.to_vec()
    };
    #[cfg(not(target_arch = "wasm32"))]
    let data = {
        let path = std::path::Path::new(env!("OUT_DIR"))
            .join("assets")
            .join(file_name);
        std::fs::read(path)?
    };

    Ok(data)
}

pub async fn load_texture(
    file_name: &str,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
) -> anyhow::Result<Texture> {
    let data = load_binary(file_name).await?;
    Texture::from_bytes(device, queue, &data, file_name)
}


pub async fn load_model(
    file_name: &str,
    texture_override: Option<&str>,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
) -> anyhow::Result<model::Model> {
    let obj_text = load_string(file_name).await?;
    let obj_cursor = Cursor::new(obj_text);
    let mut obj_reader = BufReader::new(obj_cursor);

    let (models, obj_materials) = tobj::load_obj_buf_async(
        &mut obj_reader,
        &tobj::LoadOptions {
            triangulate: true,
            single_index: true,
            ..Default::default()
        },
        |p| async move {
            match load_string(&p).await {
                Ok(mat_text) => tobj::load_mtl_buf(&mut BufReader::new(Cursor::new(mat_text))),
                Err(_) => Err(tobj::LoadError::OpenFileFailed),
            }
        },
    )
    .await?;

    let mut materials = Vec::new();

    if let Ok(mats) = obj_materials {
        for m in mats {
            let texture_name = texture_override
                .or(m.diffuse_texture.as_deref())
                .ok_or_else(|| anyhow::anyhow!("material {} has no texture", m.name))?;

            let diffuse_texture = load_texture(texture_name, device, queue).await?;
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&diffuse_texture.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&diffuse_texture.sampler),
                    },
                ],
                label: None,
            });

            materials.push(model::Material {
                name: m.name,
                diffuse_texture,
                bind_group,
            });
        }
    }

    // default texture if no material_id 
    let default_mat_id = if materials.is_empty() || models.iter().any(|m| m.mesh.material_id.is_none()) {
        let default_name = texture_override.unwrap_or("default_texture.png"); // default texture in src/assets
        let diffuse_texture = load_texture(default_name, device, queue).await?;
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&diffuse_texture.view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&diffuse_texture.sampler),
                },
            ],
            label: None,
        });

        let id = materials.len();
        materials.push(model::Material {
            name: "default".to_string(),
            diffuse_texture,
            bind_group,
        });
        id
    } else {
        0
    };

    let meshes = models
        .into_iter()
        .map(|m| {
            let coords = m
                .mesh
                .positions
                .chunks_exact(3)
                .zip(m.mesh.normals.chunks_exact(3))
                .zip(m.mesh.texcoords.chunks_exact(2));
            let vertices = coords
                .map(|((position, normals), texcoords)| model::ModelVertex {
                    position: [position[0], position[1], position[2]],
                    tex_coords: [texcoords[0], 1.0 - texcoords[1]],
                    normal: if normals.is_empty() {
                        [0.0, 0.0, 0.0]
                    } else {
                        [normals[0], normals[1], normals[2]]
                    },
                })
                .collect::<Vec<_>>();

            let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(&format!("{:?} Vertex Buffer", file_name)),
                contents: bytemuck::cast_slice(&vertices),
                usage: wgpu::BufferUsages::VERTEX,
            });
            let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(&format!("{:?} Index Buffer", file_name)),
                contents: bytemuck::cast_slice(&m.mesh.indices),
                usage: wgpu::BufferUsages::INDEX,
            });

            model::Mesh {
                name: file_name.to_string(),
                vertex_buffer,
                index_buffer,
                num_elements: m.mesh.indices.len() as u32,
                material: m.mesh.material_id.unwrap_or(default_mat_id),
            }
        })
        .collect::<Vec<_>>();

    Ok(model::Model { meshes, materials })
}

