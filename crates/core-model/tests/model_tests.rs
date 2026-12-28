use std::path::PathBuf;

use core_model::command::{AddAssetCmd, DeleteAssetCmd, InsertClipCmd, ResizeClipCmd, UndoStack};
use core_model::id::AssetId;
use core_model::marker::ColorTag;
use core_model::project::{AssetKind, MediaAsset, Project, VideoProfile};
use core_model::timeline::{ResizeEdge, TrackKind};

#[test]
fn test_resize_limits_and_atomic_asset_delete_undo() {
    let mut project = Project::new("Phase 5", VideoProfile::hd_1080p_25());
    let mut undo = UndoStack::new();
    let v1 = project.first_track_of_kind(TrackKind::Video).unwrap();

    // Video clip clamps to source duration (100f).
    let vid = MediaAsset {
        id: AssetId(0), name: "v.mp4".into(), path: PathBuf::from("v.mp4"),
        kind: AssetKind::Video, folder_id: None, tag: ColorTag::None, proxy_path: None,
        duration_frames: 100, width: Some(1920), height: Some(1080), fps_num: Some(25), fps_den: Some(1),
        codec: Some("h264".into()), audio_channels: Some(2), sample_rate: Some(48_000),
        has_audio_stream: true, color_rgba: None, slideshow_frame_duration: None, title_data: None,
    };
    undo.push_and_execute(Box::new(AddAssetCmd::new(vid)), &mut project).unwrap();
    let vid_id = *project.assets.keys().next().unwrap();
    undo.push_and_execute(Box::new(InsertClipCmd::new(vid_id, v1, 0, 0, 80)), &mut project).unwrap();
    let vc = *project.clips.keys().next().unwrap();
    undo.push_and_execute(Box::new(ResizeClipCmd::new(vc, ResizeEdge::Right, 200)), &mut project).unwrap();
    assert_eq!(project.clips[&vc].duration(), 100);

    // Image clip can extend beyond Bin duration (50f -> 250f).
    let img = MediaAsset {
        id: AssetId(0), name: "still.png".into(), path: PathBuf::from("still.png"),
        kind: AssetKind::Image, folder_id: None, tag: ColorTag::None, proxy_path: None,
        duration_frames: 50, width: Some(1920), height: Some(1080), fps_num: None, fps_den: None,
        codec: Some("png".into()), audio_channels: None, sample_rate: None,
        has_audio_stream: false, color_rgba: None, slideshow_frame_duration: None, title_data: None,
    };
    undo.push_and_execute(Box::new(AddAssetCmd::new(img)), &mut project).unwrap();
    let img_id = *project.assets.keys().last().unwrap();
    undo.push_and_execute(Box::new(InsertClipCmd::new(img_id, v1, 120, 0, 50)), &mut project).unwrap();
    let ic = *project.clips.keys().last().unwrap();
    undo.push_and_execute(Box::new(ResizeClipCmd::new(ic, ResizeEdge::Right, 370)), &mut project).unwrap();
    assert_eq!(project.clips[&ic].duration(), 250);

    // Atomic delete + undo restores both asset and timeline clip.
    assert_eq!(project.clips_using_asset(img_id).len(), 1);
    undo.push_and_execute(Box::new(DeleteAssetCmd::new(img_id)), &mut project).unwrap();
    assert!(!project.assets.contains_key(&img_id));
    assert!(!project.clips.contains_key(&ic));
    undo.undo(&mut project).unwrap();
    assert!(project.assets.contains_key(&img_id));
    assert!(project.clips.contains_key(&ic));
}
