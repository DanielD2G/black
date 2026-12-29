// Optional native SDKs. Prefer a mounted guest DLL. Without a provider, fail
// at initialization and never hand out a synthetic device, account or context.
use super::*;

#[derive(Default)]
pub(super) struct Providers {
    absent: BTreeMap<String, BTreeSet<String>>,
    messages: BTreeMap<&'static str, u64>,
}

pub(super) fn unavailable(img: &mut Image, out: u64, status: u64, invalid: u64) -> u64 {
    if img.put64(out, 0).is_ok() {
        status
    } else {
        invalid
    }
}

impl System {
    pub(super) fn sdk_guest(
        &mut self,
        img: &mut Image,
        dll: &str,
        op: &str,
        trace: bool,
    ) -> Result<bool> {
        // A mounted older SDK can lack one export but still provide others.
        if self
            .providers
            .absent
            .get(dll)
            .is_some_and(|ops| ops.contains(op))
        {
            return Ok(false);
        }
        if self.guest_import(img, dll, op, trace)? {
            return Ok(true);
        }
        self.providers
            .absent
            .entry(dll.to_owned())
            .or_default()
            .insert(op.to_owned());
        Ok(false)
    }

    fn sdk_message(&mut self, img: &mut Image, text: &'static str) -> Result<u64> {
        if let Some(p) = self.providers.messages.get(text) {
            return Ok(*p);
        }
        let p = self.alloc(img, text.len() as u64 + 1)?;
        paths::write(img, p, text, false, text.len())?;
        self.providers.messages.insert(text, p);
        Ok(p)
    }

    pub(super) fn optional_sdk(
        &mut self,
        dll: &str,
        function: &str,
        cpu: &mut Cpu,
        img: &mut Image,
    ) -> Result<Option<u64>> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let code = match (dll, function) {
            ("dxcompiler.dll", "DxcCreateInstance") | ("d3dcompiler_47.dll", "D3DLoadModule") => {
                unavailable(img, c, 0x80004001, 0x80070057)
            }
            ("d3dcompiler_47.dll", "D3DCreateLinker") => {
                unavailable(img, a, 0x80004001, 0x80070057)
            }
            ("amd_ags_x64.dll", "agsInit") => unavailable(img, a, 5, 2), // AGS_NO_AMD_DRIVER_INSTALLED
            ("amd_ags_x64.dll", "agsInitialize") => unavailable(img, c, 5, 2),
            ("amd_ags_x64.dll", "agsDeInit" | "agsDeInitialize") => 2,
            (
                "amd_ags_x64.dll",
                "agsDriverExtensionsDX11_CreateDevice" | "agsDriverExtensionsDX12_CreateDevice",
            ) => unavailable(img, d, 6, 2),
            (
                "amd_ags_x64.dll",
                "agsDriverExtensionsDX11_SetDiskShaderCacheEnabled"
                | "agsDriverExtensionsDX11_SetMaxAsyncCompileThreadCount"
                | "agsDriverExtensionsDX12_DestroyDevice"
                | "agsDriverExtensionsDX12_PopMarker"
                | "agsDriverExtensionsDX12_PushMarker"
                | "agsDriverExtensionsDX12_SetMarker",
            ) => 6,
            ("amd_fidelityfx_dx12.dll", "ffxCreateContext") => unavailable(img, a, 4, 6),
            (
                "amd_fidelityfx_dx12.dll",
                "ffxConfigure" | "ffxDestroyContext" | "ffxDispatch" | "ffxQuery",
            ) => 4, // FFX_API_RETURN_NO_PROVIDER
            ("libxess.dll", "xessD3D12CreateContext") => {
                unavailable(img, b, 0xffffffff, 0xfffffffc)
            }
            (
                "libxess.dll",
                "xessD3D12Execute"
                | "xessD3D12Init"
                | "xessDestroyContext"
                | "xessGetOptimalInputResolution"
                | "xessSetExposureMultiplier"
                | "xessSetJitterScale"
                | "xessSetMaxResponsiveMaskValue"
                | "xessSetVelocityScale",
            ) => 0xfffffff8, // XESS_RESULT_ERROR_INVALID_CONTEXT
            (
                "gfsdk_aftermath_lib.x64.dll",
                "GFSDK_Aftermath_DX12_Initialize" | "GFSDK_Aftermath_EnableGpuCrashDumps",
            ) => 0xbad00016, // FAIL_Disabled
            (
                "gfsdk_aftermath_lib.x64.dll",
                "GFSDK_Aftermath_DX12_RegisterResource"
                | "GFSDK_Aftermath_DisableGpuCrashDumps"
                | "GFSDK_Aftermath_GetCrashDumpStatus",
            ) => 0xbad00002,
            ("gfsdk_ssao_d3d12.win64.dll", "GFSDK_SSAO_CreateContext_D3D12") => {
                unavailable(img, d, 14, 2)
            }
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            ("sl.interposer.dll", "D3D12SerializeRootSignature") => {
                return self.d3d12(function, cpu, img).map(Some);
            }
            #[cfg(not(any(target_os = "android", black_mac_vulkan)))]
            ("sl.interposer.dll", "D3D12SerializeRootSignature") => {
                unavailable(img, c, 0x80004001, 0x80070057)
            }
            ("sl.interposer.dll", "slInit") => 6, // eErrorNoSupportedAdapterFound
            ("sl.interposer.dll", "slIsFeatureSupported") => 32,
            ("sl.interposer.dll", "slGetFeatureFunction") => unavailable(img, c, 21, 25),
            ("sl.interposer.dll", "slGetNewFrameToken") => unavailable(img, a, 21, 25),
            (
                "sl.interposer.dll",
                "slEvaluateFeature" | "slFreeResources" | "slSetConstants" | "slSetD3DDevice"
                | "slSetFeatureLoaded" | "slSetTag" | "slShutdown",
            ) => 21,
            ("granny2_x64.dll", "GrannyFindAllowedLODError" | "GrannyGetControlLocalDuration") => {
                cpu.ymm[0][0] = 0;
                0
            }
            ("granny2_x64.dll", "GrannyGetLogMessageOriginString") => {
                self.sdk_message(img, "Unknown")?
            }
            // No decoder or animation runtime. Queries return zero, constructors
            // return NULL and the void cleanup/configuration calls do nothing.
            (
                "granny2_x64.dll",
                "GrannyVersionsMatch_"
                | "GrannyFileCRCIsValidFromMemory"
                | "GrannyReadEntireFileFromMemory"
                | "GrannyGetFileInfo"
                | "GrannyGetStringDatabase"
                | "GrannyPlayControlledAnimation"
                | "GrannyInstantiateModel"
                | "GrannyNewMeshBinding"
                | "GrannyNewTrackMask"
                | "GrannyNewLocalPose"
                | "GrannyNewWorldPose"
                | "GrannyGetWorldPose4x4"
                | "GrannyGetWorldPoseComposite4x4Array"
                | "GrannyGetMeshBindingBoneCount"
                | "GrannyGetMeshBindingToBoneIndices"
                | "GrannyGetMeshIndexCount"
                | "GrannyGetMeshVertexCount"
                | "GrannyGetMeshVertices"
                | "GrannyGetControlLoopCount"
                | "GrannyGetBoneCountForLOD"
                | "GrannyFreeControl"
                | "GrannyFreeFile"
                | "GrannyFreeFileSection"
                | "GrannyFreeLocalPose"
                | "GrannyFreeMeshBinding"
                | "GrannyFreeModelInstance"
                | "GrannyFreeTrackMask"
                | "GrannyFreeWorldPose"
                | "GrannySetAllocator"
                | "GrannyFilterAllMessages"
                | "GrannyFilterMessage"
                | "GrannySetLogCallback"
                | "GrannySetLogFileName"
                | "GrannyRemapFileStrings"
                | "GrannySetControlClock"
                | "GrannySetControlLoopCount"
                | "GrannySetSkeletonTrackMaskChainDownwards"
                | "GrannySetSkeletonTrackMaskChainUpwards"
                | "GrannySetTrackMaskBoneWeight"
                | "GrannyBuildCameraMatrices"
                | "GrannyInitializeDefaultCamera"
                | "GrannySetCameraAspectRatios"
                | "GrannySetCameraNearFar"
                | "GrannyBuildRestLocalPose"
                | "GrannyBuildWorldPoseLOD"
                | "GrannyCopyMeshIndices"
                | "GrannyLocalPoseFromWorldPose"
                | "GrannySampleSingleModelAnimationLOD"
                | "GrannyAdditiveBlend"
                | "GrannyLinearBlend"
                | "GrannyMaskedAdditiveBlend"
                | "GrannyModulationCompositeLocalPose",
            ) => 0,
            (
                "crs-client.dll",
                "?GetStructuredData@StructuredData@sce@@YAPEAV112@XZ"
                | "?addValue@StructuredData@1sce@@QEAAXPEBD0@Z"
                | "?endStructuredData@StructuredData@1sce@@QEAAXXZ"
                | "crs_add_attachment"
                | "crs_get_client_id"
                | "crs_get_report_id"
                | "crs_notify_handler"
                | "crs_start_handler",
            ) => 0,
            // EOS is delay-loaded: initialization must fail before any asynchronous
            // requests can be submitted. No user, storage or network is exposed.
            ("eossdk-win64-shipping.dll", "EOS_Initialize") => {
                if a == 0 {
                    10
                } else {
                    14
                }
            }
            ("eossdk-win64-shipping.dll", "EOS_EResult_ToString") => self.sdk_message(
                img,
                match a as u32 {
                    0 => "EOS_Success",
                    10 => "EOS_InvalidParameters",
                    14 => "EOS_NotConfigured",
                    16 => "EOS_NotImplemented",
                    _ => "EOS_UnexpectedError",
                },
            )?,
            ("eossdk-win64-shipping.dll", "EOS_EResult_IsOperationComplete") => {
                u64::from(a as u32 != 19)
            }
            (
                "eossdk-win64-shipping.dll",
                "EOS_Shutdown"
                | "EOS_Logging_SetCallback"
                | "EOS_Logging_SetLogLevel"
                | "EOS_Platform_SetOverrideLocaleCode"
                | "EOS_ProductUserId_ToString"
                | "EOS_PlayerDataStorageFileTransferRequest_CancelRequest"
                | "EOS_PlayerDataStorage_DeleteCache",
            ) => 14,
            (
                "eossdk-win64-shipping.dll",
                "EOS_IntegratedPlatform_CreateIntegratedPlatformOptionsContainer",
            ) => unavailable(img, b, 14, 10),
            (
                "eossdk-win64-shipping.dll",
                "EOS_Achievements_CopyPlayerAchievementByIndex"
                | "EOS_PlayerDataStorage_CopyFileMetadataAtIndex",
            ) => unavailable(img, c, 14, 10),
            ("eossdk-win64-shipping.dll", "EOS_Auth_CopyUserAuthToken") => {
                unavailable(img, d, 14, 10)
            }
            (
                "eossdk-win64-shipping.dll",
                "EOS_Platform_Create"
                | "EOS_Platform_Tick"
                | "EOS_Platform_Release"
                | "EOS_Platform_GetAuthInterface"
                | "EOS_Platform_GetAchievementsInterface"
                | "EOS_Platform_GetConnectInterface"
                | "EOS_Platform_GetPlayerDataStorageInterface"
                | "EOS_Auth_GetLoggedInAccountByIndex"
                | "EOS_Auth_GetLoggedInAccountsCount"
                | "EOS_Auth_GetLoginStatus"
                | "EOS_Auth_Login"
                | "EOS_Auth_Logout"
                | "EOS_Auth_DeletePersistentAuth"
                | "EOS_Auth_Token_Release"
                | "EOS_Connect_AddNotifyAuthExpiration"
                | "EOS_Connect_RemoveNotifyAuthExpiration"
                | "EOS_Connect_CreateUser"
                | "EOS_Connect_GetLoggedInUserByIndex"
                | "EOS_Connect_GetLoggedInUsersCount"
                | "EOS_Connect_GetLoginStatus"
                | "EOS_Connect_Login"
                | "EOS_Achievements_GetPlayerAchievementCount"
                | "EOS_Achievements_PlayerAchievement_Release"
                | "EOS_Achievements_QueryDefinitions"
                | "EOS_Achievements_UnlockAchievements"
                | "EOS_EpicAccountId_IsValid"
                | "EOS_ProductUserId_IsValid"
                | "EOS_IntegratedPlatformOptionsContainer_Release"
                | "EOS_PlayerDataStorageFileTransferRequest_Release"
                | "EOS_PlayerDataStorage_FileMetadata_Release"
                | "EOS_PlayerDataStorage_DeleteFile"
                | "EOS_PlayerDataStorage_QueryFileList"
                | "EOS_PlayerDataStorage_ReadFile"
                | "EOS_PlayerDataStorage_WriteFile",
            ) => 0,
            _ => return Ok(None),
        };
        Ok(Some(code))
    }
}
