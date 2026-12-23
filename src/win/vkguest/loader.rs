// GetProcAddress exposes Vulkan loader entry points. A loader export does not
// advertise an extension or add a graphics queue to the transfer-only device.
// vkGet*ProcAddr still uses the instance/device scopes in the parent module.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum Entry {
    Command,
    Destroy,
    Feature,
    Extension,
    Format,
    NoImage,
    NoPresentation,
    Zero(usize, usize),
}

pub(super) fn lookup(op: &str) -> Option<Entry> {
    use Entry::*;
    Some(match op {
        "vkCmdBeginQuery"
        | "vkCmdBeginRenderPass"
        | "vkCmdBindDescriptorSets"
        | "vkCmdBindIndexBuffer"
        | "vkCmdBindPipeline"
        | "vkCmdBindVertexBuffers"
        | "vkCmdBlitImage"
        | "vkCmdClearAttachments"
        | "vkCmdClearColorImage"
        | "vkCmdClearDepthStencilImage"
        | "vkCmdCopyBufferToImage"
        | "vkCmdCopyImage"
        | "vkCmdCopyImageToBuffer"
        | "vkCmdCopyQueryPoolResults"
        | "vkCmdDispatch"
        | "vkCmdDispatchIndirect"
        | "vkCmdDraw"
        | "vkCmdDrawIndexed"
        | "vkCmdDrawIndexedIndirect"
        | "vkCmdDrawIndirect"
        | "vkCmdEndQuery"
        | "vkCmdEndRenderPass"
        | "vkCmdExecuteCommands"
        | "vkCmdFillBuffer"
        | "vkCmdNextSubpass"
        | "vkCmdPipelineBarrier"
        | "vkCmdPushConstants"
        | "vkCmdResetEvent"
        | "vkCmdResetQueryPool"
        | "vkCmdResolveImage"
        | "vkCmdSetBlendConstants"
        | "vkCmdSetDepthBias"
        | "vkCmdSetDepthBounds"
        | "vkCmdSetEvent"
        | "vkCmdSetLineWidth"
        | "vkCmdSetScissor"
        | "vkCmdSetStencilCompareMask"
        | "vkCmdSetStencilReference"
        | "vkCmdSetStencilWriteMask"
        | "vkCmdSetViewport"
        | "vkCmdUpdateBuffer"
        | "vkCmdWaitEvents"
        | "vkCmdWriteTimestamp" => Command,
        "vkDestroyBufferView"
        | "vkDestroyDescriptorPool"
        | "vkDestroyDescriptorSetLayout"
        | "vkDestroyEvent"
        | "vkDestroyFence"
        | "vkDestroyFramebuffer"
        | "vkDestroyImage"
        | "vkDestroyImageView"
        | "vkDestroyPipeline"
        | "vkDestroyPipelineCache"
        | "vkDestroyPipelineLayout"
        | "vkDestroyQueryPool"
        | "vkDestroyRenderPass"
        | "vkDestroySampler"
        | "vkDestroySemaphore"
        | "vkDestroyShaderModule"
        | "vkDestroySurfaceKHR"
        | "vkDestroySwapchainKHR"
        | "vkUpdateDescriptorSets" => Destroy,
        "vkCreateDisplayModeKHR"
        | "vkCreateDisplayPlaneSurfaceKHR"
        | "vkCreateSharedSwapchainsKHR"
        | "vkCreateSwapchainKHR"
        | "vkCreateWin32SurfaceKHR"
        | "vkAcquireNextImageKHR"
        | "vkGetDisplayModePropertiesKHR"
        | "vkGetDisplayPlaneCapabilitiesKHR"
        | "vkGetDisplayPlaneSupportedDisplaysKHR"
        | "vkGetPhysicalDeviceDisplayPlanePropertiesKHR"
        | "vkGetPhysicalDeviceDisplayPropertiesKHR"
        | "vkGetPhysicalDeviceSurfaceCapabilitiesKHR"
        | "vkGetPhysicalDeviceSurfaceFormatsKHR"
        | "vkGetPhysicalDeviceSurfacePresentModesKHR"
        | "vkGetPhysicalDeviceSurfaceSupportKHR"
        | "vkGetSwapchainImagesKHR"
        | "vkQueuePresentKHR" => Extension,
        "vkGetPhysicalDeviceWin32PresentationSupportKHR" => NoPresentation,
        "vkGetPhysicalDeviceFormatProperties" => Zero(8, 12),
        "vkGetImageMemoryRequirements" => Zero(8, 24),
        "vkGetImageSparseMemoryRequirements" => Zero(8, 4),
        "vkGetImageSubresourceLayout" => Zero(9, 40),
        "vkGetDeviceMemoryCommitment" | "vkGetRenderAreaGranularity" => Zero(8, 8),
        "vkGetPhysicalDeviceSparseImageFormatProperties" => NoImage,
        "vkGetPhysicalDeviceImageFormatProperties" | "vkCreateImage" => Format,
        "vkAllocateDescriptorSets"
        | "vkBindImageMemory"
        | "vkCreateBufferView"
        | "vkCreateComputePipelines"
        | "vkCreateDescriptorPool"
        | "vkCreateDescriptorSetLayout"
        | "vkCreateEvent"
        | "vkCreateFence"
        | "vkCreateFramebuffer"
        | "vkCreateGraphicsPipelines"
        | "vkCreateImageView"
        | "vkCreatePipelineCache"
        | "vkCreatePipelineLayout"
        | "vkCreateQueryPool"
        | "vkCreateRenderPass"
        | "vkCreateSampler"
        | "vkCreateSemaphore"
        | "vkCreateShaderModule"
        | "vkFreeDescriptorSets"
        | "vkGetEventStatus"
        | "vkGetFenceStatus"
        | "vkGetPipelineCacheData"
        | "vkGetQueryPoolResults"
        | "vkMergePipelineCaches"
        | "vkQueueBindSparse"
        | "vkResetDescriptorPool"
        | "vkResetEvent"
        | "vkResetFences"
        | "vkSetEvent"
        | "vkWaitForFences" => Feature,
        _ => return None,
    })
}

impl Entry {
    pub(super) fn call(self, sys: &mut System, cpu: &Cpu, img: &mut Image) -> Vk {
        match self {
            Self::Command => {
                // Void recording commands report failure from vkEndCommandBuffer.
                #[cfg(any(target_os = "android", black_mac_vulkan))]
                for device in sys.vkguest.devices.values_mut() {
                    if device.reject_command(cpu.gpr[1]) {
                        break;
                    }
                }
                let _ = sys;
                Err(FEATURE)
            }
            Self::Feature => Err(FEATURE),
            Self::Extension => Err(EXTENSION),
            Self::Format => Err(-11), // VK_ERROR_FORMAT_NOT_SUPPORTED
            Self::NoPresentation | Self::Destroy => Ok(()),
            Self::Zero(reg, len) => {
                output(img, cpu.gpr[reg], len)?.fill(0);
                Ok(())
            }
            Self::NoImage => {
                let p = cpu.gpr[4].checked_add(56).ok_or(INVALID)?;
                let count = img.read64(p).map_err(|_| INVALID)?;
                output(img, count, 4)?.fill(0);
                Ok(())
            }
        }
    }
}
