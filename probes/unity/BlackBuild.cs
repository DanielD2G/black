using System;
using UnityEditor;
using UnityEditor.Build.Reporting;
using UnityEditor.SceneManagement;
using UnityEngine;
using UnityEngine.Rendering;

public static class BlackBuild
{
    public static void Build()
    {
        var scene = EditorSceneManager.NewScene(NewSceneSetup.EmptyScene, NewSceneMode.Single);
        var obj = new GameObject("Probe", typeof(Camera), typeof(BlackProbe));
        var camera = obj.GetComponent<Camera>();
        camera.clearFlags = CameraClearFlags.SolidColor;
        camera.backgroundColor = Color.red;
        const string path = "Assets/Probe.unity";
        if (!EditorSceneManager.SaveScene(scene, path))
            throw new Exception("Cannot save probe");
        const BuildTarget target = BuildTarget.StandaloneWindows64;
        PlayerSettings.SetUseDefaultGraphicsAPIs(target, false);
        PlayerSettings.SetGraphicsAPIs(target, new [] { GraphicsDeviceType.Direct3D11 });
        PlayerSettings.defaultScreenWidth = 640;
        PlayerSettings.defaultScreenHeight = 360;
        PlayerSettings.fullScreenMode = FullScreenMode.Windowed;
        PlayerSettings.companyName = "Black";
        PlayerSettings.productName = "BlackProbe";
        PlayerSettings.runInBackground = true;
        var report = BuildPipeline.BuildPlayer(new [] { path }, "Output/BlackProbe.exe", target, BuildOptions.None);
        if (report.summary.result != BuildResult.Succeeded)
            throw new Exception("Player build failed");
    }
}
