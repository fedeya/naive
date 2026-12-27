#![cfg(unix)]

#[path = "../src/protocol.rs"]
pub mod protocol;
#[path = "../src/agents/wire.rs"]
pub mod wire;

use std::{path::Path, time::Duration};

use naive_backend::{image_cached, reuse_image};
use naive_core::{Action, AgentEvent, ConversationRef, Uuid, Workspace};
use serde_json::{Value, json};
use tokio::{io::AsyncReadExt, net::UnixStream, process::Command, time::timeout};
use wire::{Reply, Request};

const PROVIDER: &str = r#"
return {
  capabilities = { history = true, respond = true },
  connect = function()
    local saved, pending, expired, legacy
    return {
      respond = function() end,
      submit = function(run, _, directory)
        local create = run.thumbnail
        local source = { path = directory .. "/5.png" }
        assert(rawequal(create, run.thumbnail))
        local ok, reason = pcall(function() run:thumbnail(source) end)
        assert(not ok and tostring(reason):find("run.thumbnail(source)", 1, true))
        local picture = assert(create(source))
        local item = { id = "run", kind = "tool", title = "Image", status = "completed",
          data = { thumbnail = picture, images = { { index = 2, thumbnail = picture } } } }
        run:item(item)
        run:item(item)
        run:signal { chart = picture }
        run:request { id = "view", kind = "review", title = "View",
          actions = { { id = "ok", label = "OK" } }, data = { chart = picture } }
        local render = naive.message_data
        naive.message_data = function(text, cwd, restored, thumbnail)
          assert(not restored and rawequal(create, thumbnail))
          return render(text, cwd, restored, thumbnail)
        end
        run:final("final", "![image](./5.png)")
        naive.message_data = render
        run:finish("completed", nil, 4627)
        assert(create(source) == nil)
      end,
      history = function(id, done, cursor, _, directory, _, create)
        local thumbnail = assert(create)
        local items = {}
        local function add(pic)
          items[#items + 1] = {
            kind = "tool", id = tostring(#items + 1), title = "Image",
            status = "completed", data = { thumbnail = pic }
          }
        end
        local function picture(i)
          return assert(thumbnail { path = directory .. "/" .. i .. ".png" })
        end
        local function finish()
          done({ { prompt = id, status = "completed", duration_ms = 1234, items = items } })
        end
        if cursor == "scaled" then
          for i = 6, 10 do
            local image = picture(i)
            if i == 6 then saved = image end
            add(image)
          end
        elseif cursor == "legacy" or cursor == "before" or cursor == "after" then
          local i = cursor == "legacy" and 11 or cursor == "before" and 12 or 13
          local source = { path = directory .. "/" .. i .. ".png" }
          if cursor ~= "after" then legacy = assert(naive.thumbnail(source)) end
          saved = cursor == "legacy" and legacy or picture(i)
          if cursor == "after" then legacy = assert(naive.thumbnail(source)) end
          add(saved)
        elseif cursor == "late" then
          add(legacy)
        elseif cursor == "deep-copy" then
          add(naive.json.decode(naive.json.encode(saved)))
        elseif cursor == "markdown" then
          local render = naive.message_data
          naive.message_data = function(text, cwd, restored, make)
            assert(restored and rawequal(make, thumbnail))
            return render(text, cwd, false, make)
          end
          items[1] = { id = "md", kind = "message", status = "completed", text = "![chart](./5.png)" }
          finish()
          naive.message_data = render
          return
        elseif cursor == "custom" then
          add(picture(1))
          add(picture(2))
          items[1].data = { chart = items[1].data.thumbnail }
          items[2].data = { details = { plots = { { content = items[2].data.thumbnail } } } }
        elseif cursor == "cancel" then
          saved = picture(5)
          done(nil, "cancelled")
          assert(thumbnail { path = directory .. "/5.png" } == nil)
          return
        elseif cursor == "hold" then
          saved = picture(5)
          expired = thumbnail
          pending = function()
            add(saved)
            add(saved)
            finish()
          end
          return
        elseif cursor == "foreign" then
          add(saved)
          finish()
          pending()
          pending = nil
          return
        elseif cursor == "fresh" then
          assert(expired { path = directory .. "/5.png" } == nil)
          add(picture(5))
        elseif cursor == "mutated" then
          local changed = picture(5)
          changed.width = changed.width + 1
          add(changed)
        elseif cursor == "large" then
          saved = picture(1)
          add(saved)
          for i = 2, 5 do add(picture(i)) end
        elseif cursor == "reuse" then
          add(saved)
        else
          add({ graphic = saved.graphic })
        end
        finish()
      end,
    }
  end,
}
"#;

fn fixtures(dir: &Path) {
    std::fs::create_dir_all(dir.join("sessions")).unwrap();
    std::fs::write(dir.join("sample.lua"), PROVIDER).unwrap();
    let mut seed = 73431u32;
    for i in 1..=13 {
        let (w, h) = if i <= 5 { (1280, 1024) } else { (1600, 1200) };
        let mut pixels = image::RgbaImage::new(w, h);
        for byte in pixels.as_flat_samples_mut().samples {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *byte = (seed >> 24) as u8;
        }
        use image::codecs::png::{CompressionType, FilterType, PngEncoder};
        let file = std::fs::File::create(dir.join(format!("{i}.png"))).unwrap();
        pixels
            .write_with_encoder(PngEncoder::new_with_quality(
                file,
                CompressionType::Fast,
                FilterType::NoFilter,
            ))
            .unwrap();
    }
}

struct Blocks<'a>(&'a mut UnixStream);

impl naive_backend::ImageInput for Blocks<'_> {
    async fn fill(&mut self, part: &mut [u8]) -> std::io::Result<()> {
        for block in part.chunks_mut(wire::BLOCK) {
            assert_eq!(self.0.read_u32().await? as usize, block.len());
            self.0.read_exact(block).await?;
        }
        Ok(())
    }
}

async fn next(socket: &mut UnixStream) -> Reply {
    protocol::receive(socket, protocol::AGENTS)
        .await
        .unwrap()
        .unwrap()
}

async fn send(socket: &mut UnixStream, request: Request) {
    protocol::send(socket, &request).await.unwrap();
}

async fn fill_workspace_cache() {
    let lua = mlua::Lua::new();
    for width in 1..=128 {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(width, 1)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let input = mlua::Value::String(lua.create_string(png.into_inner()).unwrap());
        let poll = naive_backend::decode_image(&lua, input).unwrap();
        loop {
            let (done, result) = poll.call::<(bool, Option<mlua::Table>)>(false).unwrap();
            if done {
                assert!(result.is_some());
                break;
            }
            tokio::task::yield_now().await;
        }
    }
}

async fn request_history(socket: &mut UnixStream, dir: &Path, uuid: Uuid, cursor: &str) {
    let session = Workspace::default().create(dir.into());
    let action = Action::LoadHistory {
        session,
        directory: dir.into(),
        follow: false,
        limit: 10,
        conversation: ConversationRef {
            provider: "sample".into(),
            native_id: "example".into(),
        },
        cursor: Some(cursor.into()),
    };
    send(
        socket,
        Request::Action {
            session: uuid,
            provider: "sample".into(),
            action: Box::new(action),
        },
    )
    .await;
}

async fn read_history(
    socket: &mut UnixStream,
    uuid: Uuid,
    cursor: &str,
) -> (Vec<Value>, Vec<String>) {
    let mut hits = Vec::new();
    let mut offered = Vec::new();
    let mut received = Vec::new();
    let (mut png, mut source) = (0, 0);
    loop {
        match next(socket).await {
            Reply::Capabilities(..) | Reply::Options(..) => {}
            Reply::CheckImages(keys) => {
                assert!(offered.is_empty());
                offered = keys;
                hits = offered
                    .iter()
                    .filter(|key| reuse_image(key))
                    .cloned()
                    .collect();
                send(socket, Request::CachedImages(hits.clone())).await;
            }
            Reply::LiveImage(session, header) => {
                assert_eq!(session, uuid);
                let info = serde_json::to_value(&header).unwrap();
                png += info["png"].as_u64().unwrap();
                source += info["source"].as_u64().unwrap();
                if info["original"] == json!([1600, 1200]) {
                    assert_eq!(info["dimensions"], json!([1440, 1080]));
                    assert!(info["source"].as_u64().unwrap() > 0);
                } else {
                    assert_eq!(info["source"], 0);
                    assert_eq!(info["dimensions"], info["original"]);
                }
                let key = info["key"].as_str().unwrap();
                assert!(!image_cached(key).0);
                header.receive_with(Blocks(socket)).await.unwrap();
                assert!(reuse_image(key));
                received.push(key.to_owned());
            }
            Reply::Agent(id, AgentEvent::History { result, .. }) => {
                assert_eq!(id, uuid);
                let mut turns = result.unwrap();
                assert_eq!(turns[0].duration_ms, Some(1234));
                let pictures = turns
                    .remove(0)
                    .items
                    .into_iter()
                    .map(|item| {
                        let data = &item.info.data;
                        let pic = data
                            .get("thumbnail")
                            .or_else(|| data.get("chart"))
                            .or_else(|| data.pointer("/images/0/thumbnail"))
                            .or_else(|| data.pointer("/details/plots/0/content"))
                            .unwrap()
                            .clone();
                        assert!(pic.get("source").is_none());
                        assert!(pic["graphic"].is_string());
                        assert!(serde_json::to_vec(&pic).unwrap().len() < 64 << 10);
                        pic
                    })
                    .collect::<Vec<_>>();
                eprintln!(
                    "{cursor}: references={} offered={} received={} png={png} source={source}",
                    pictures.len(),
                    offered.len(),
                    received.len()
                );
                assert_eq!(offered.len(), received.len() + hits.len());
                assert!(
                    offered
                        .iter()
                        .all(|key| hits.contains(key) || received.contains(key))
                );
                return (pictures, offered);
            }
            reply => panic!("{reply:?}"),
        }
    }
}

async fn exercise(dir: &Path) {
    let path = dir.join("host.sock");
    let mut host = Command::new(env!("CARGO_BIN_EXE_naive"))
        .env("NAIVE_DATA_DIR", dir)
        .arg("agents")
        .arg(&path)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    eprintln!(
        "host={} workspace={}",
        host.id().unwrap(),
        std::process::id()
    );
    let mut socket = loop {
        if let Ok(socket) = UnixStream::connect(&path).await {
            break socket;
        }
        assert!(host.try_wait().unwrap().is_none());
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    assert!(matches!(
        next(&mut socket).await,
        Reply::Welcome(wire::VERSION)
    ));
    send(&mut socket, Request::Attach).await;
    assert!(matches!(next(&mut socket).await, Reply::Ready));
    let provider =
        json!({"name":"sample","module":"sample","path":dir.join("?.lua"),"dirs":[],"flags":{}});
    send(
        &mut socket,
        Request::Open(vec![serde_json::from_value(provider).unwrap()]),
    )
    .await;
    let uuid = Uuid::now_v7();
    request_history(&mut socket, dir, uuid, "large").await;
    let (page, offered) = read_history(&mut socket, uuid, "large").await;
    assert_eq!(page.len(), 5);
    assert_eq!(offered.len(), 5);
    for pic in &page {
        assert!(offered.iter().any(|k| *k == pic["graphic"]));
    }
    let first = page[0]["graphic"].as_str().unwrap();
    assert_eq!(image_cached(first), (false, false));
    for (session, cursor) in [(uuid, "reuse"), (Uuid::now_v7(), "reuse"), (uuid, "copy")] {
        request_history(&mut socket, dir, session, cursor).await;
        let (_, offers) = read_history(&mut socket, session, cursor).await;
        assert!(offers.is_empty());
    }
    let b = Uuid::now_v7();
    request_history(&mut socket, dir, uuid, "hold").await;
    request_history(&mut socket, dir, b, "foreign").await;
    let (foreign, offers) = read_history(&mut socket, b, "foreign").await;
    assert!(offers.is_empty());
    let (own, offers) = read_history(&mut socket, uuid, "hold").await;
    assert_eq!(own, [foreign[0].clone(), foreign[0].clone()]);
    assert_eq!(offers, [page[4]["graphic"].as_str().unwrap()]);
    for (cursor, count) in [("mutated", 0), ("copy", 0), ("reuse", 0), ("fresh", 1)] {
        request_history(&mut socket, dir, b, cursor).await;
        let (_, offers) = read_history(&mut socket, b, cursor).await;
        assert_eq!(offers.len(), count);
    }
    request_history(&mut socket, dir, b, "cancel").await;
    assert!(
        matches!(next(&mut socket).await, Reply::Agent(owner, AgentEvent::History{ result:Err(reason), .. }) if owner == b && reason == "cancelled")
    );
    request_history(&mut socket, dir, b, "reuse").await;
    assert!(read_history(&mut socket, b, "cancelled").await.1.is_empty());
    let mut workspace = Workspace::default();
    let id = workspace.create(dir.into());
    workspace.set_draft(id, "render".into()).unwrap();
    let submit = workspace.submit(id).unwrap();
    send(
        &mut socket,
        Request::Action {
            session: b,
            provider: "sample".into(),
            action: Box::new(Action::Submit(submit)),
        },
    )
    .await;
    let Reply::CheckImages(keys) = next(&mut socket).await else {
        panic!("missing run image offer")
    };
    assert_eq!(keys, [page[4]["graphic"].as_str().unwrap()]);
    assert!(reuse_image(&keys[0]));
    send(&mut socket, Request::CachedImages(keys)).await;
    assert!(
        matches!(next(&mut socket).await, Reply::Agent(owner, AgentEvent::Turn{ change: naive_core::Change::Item(_),..}) if owner == b)
    );
    fill_workspace_cache().await;
    let key = page[4]["graphic"].as_str().unwrap();
    assert_eq!(image_cached(key), (false, false));
    let Reply::CheckImages(keys) = next(&mut socket).await else {
        panic!("repeated item lost its offer")
    };
    assert_eq!(keys, [key]);
    send(&mut socket, Request::CachedImages(Vec::new())).await;
    let Reply::LiveImage(owner, header) = next(&mut socket).await else {
        panic!("missing repeated image")
    };
    assert_eq!(owner, b);
    header.receive_with(Blocks(&mut socket)).await.unwrap();
    assert!(reuse_image(key));
    assert!(
        matches!(next(&mut socket).await, Reply::Agent(owner, AgentEvent::Turn{ change: naive_core::Change::Item(_),..}) if owner == b)
    );
    for kind in ["signal", "request", "final"] {
        let Reply::CheckImages(keys) = next(&mut socket).await else {
            panic!("missing {kind} image offer")
        };
        assert_eq!(keys, [key]);
        send(&mut socket, Request::CachedImages(keys)).await;
        let Reply::Agent(owner, event) = next(&mut socket).await else {
            panic!("missing {kind}")
        };
        assert_eq!(owner, b);
        match event {
            AgentEvent::Signal { data, .. } if kind == "signal" => {
                assert_eq!(data["chart"]["graphic"], key)
            }
            AgentEvent::Turn {
                change: naive_core::Change::Requested(r),
                ..
            } if kind == "request" => assert_eq!(r.data["chart"]["graphic"], key),
            AgentEvent::Turn {
                change: naive_core::Change::Item(item),
                ..
            } if kind == "final" => {
                assert_eq!(item.info.data["images"][0]["thumbnail"]["graphic"], key)
            }
            other => panic!("unexpected {kind} event {other:?}"),
        }
    }
    assert!(
        matches!(next(&mut socket).await, Reply::Agent(owner, AgentEvent::Turn{ change: naive_core::Change::Finished(_),duration_ms:Some(4627),..}) if owner == b)
    );
    request_history(&mut socket, dir, b, "fresh").await;
    assert!(matches!(next(&mut socket).await, Reply::CheckImages(keys) if keys.len()==1));
    send(&mut socket, Request::Park).await;
    drop(socket);
    let mut socket = UnixStream::connect(&path).await.unwrap();
    assert!(matches!(
        next(&mut socket).await,
        Reply::Welcome(wire::VERSION)
    ));
    send(&mut socket, Request::Attach).await;
    assert!(matches!(next(&mut socket).await, Reply::Handoff(_)));
    let mut turns = 0;
    let mut adopted = Vec::new();
    loop {
        match next(&mut socket).await {
            Reply::Capabilities(..) | Reply::Options(..) => {}
            Reply::Image(header) => {
                let info = serde_json::to_value(&header).unwrap();
                adopted.push(info["key"].as_str().unwrap().to_string());
                header.receive(&mut socket).await.unwrap();
            }
            Reply::Turn(owner, _) => {
                assert_eq!(owner, b);
                turns += 1;
            }
            Reply::Ready => break,
            other => panic!("unexpected replay {other:?}"),
        }
    }
    assert_eq!(turns, 1);
    assert_eq!(adopted, [key]);
    request_history(&mut socket, dir, b, "fresh").await;
    assert_eq!(read_history(&mut socket, b, "reconnected").await.1.len(), 1);
    scaled(&mut socket, dir, uuid, b).await;
    send(&mut socket, Request::Stop).await;
    assert!(host.wait().await.unwrap().success());
}

async fn scaled(socket: &mut UnixStream, dir: &Path, a: Uuid, b: Uuid) {
    async fn page(socket: &mut UnixStream, dir: &Path, id: Uuid, cursor: &str) -> usize {
        request_history(socket, dir, id, cursor).await;
        let (pictures, offers) = read_history(socket, id, cursor).await;
        for key in &offers {
            assert!(pictures.iter().any(|p| p["graphic"] == *key));
        }
        offers.len()
    }
    let mut observed = Vec::new();
    for cursor in ["legacy", "before", "after", "scaled"] {
        let own = page(socket, dir, a, cursor).await;
        fill_workspace_cache().await;
        let bare = page(socket, dir, b, "copy").await;
        fill_workspace_cache().await;
        let json = page(socket, dir, b, "deep-copy").await;
        let late = if cursor != "scaled" {
            page(socket, dir, a, "late").await
        } else {
            0
        };
        observed.push((cursor, own, bare, json, late));
    }
    let custom = page(socket, dir, a, "custom").await;
    eprintln!("origin, own, key, copy, late = {observed:?}, nested = {custom}");
    assert_eq!(
        observed,
        [
            ("legacy", 1, 0, 0, 1),
            ("before", 1, 0, 0, 1),
            ("after", 1, 0, 0, 1),
            ("scaled", 5, 0, 0, 0),
        ]
    );
    assert_eq!(custom, 2);
    assert_eq!(page(socket, dir, a, "markdown").await, 1);
}

#[tokio::test]
async fn large_agent_page_keeps_its_first_image_until_delivery() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let path = dir.path().to_owned();
    tokio::task::spawn_blocking(move || fixtures(&path))
        .await
        .unwrap();
    timeout(Duration::from_secs(60), exercise(dir.path()))
        .await
        .unwrap();
}
