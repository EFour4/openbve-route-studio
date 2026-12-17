
// dlss_wgpu 4 does not yet expose render hints. Its generated static C
// wrapper calls the SDK inline helper. Apply hints to that parameter map
// only. The helper and every NGX ABI declaration come from the original SDK.
static inline NVSDK_NGX_Result studio_create_sr(
    VkCommandBuffer list, unsigned creation, unsigned visibility,
    NVSDK_NGX_Handle **handle, NVSDK_NGX_Parameter *params,
    NVSDK_NGX_DLSS_Create_Params *description)
{
    const char *keys[] = {
        NVSDK_NGX_Parameter_DLSS_Hint_Render_Preset_Quality,
        NVSDK_NGX_Parameter_DLSS_Hint_Render_Preset_Balanced,
        NVSDK_NGX_Parameter_DLSS_Hint_Render_Preset_Performance
    };
    for (unsigned i = 0; i < sizeof(keys) / sizeof(keys[0]); ++i) {
        unsigned preset = 0;
        NVSDK_NGX_Parameter_SetUI(params, keys[i], NVSDK_NGX_DLSS_Hint_Render_Preset_M);
        if (NVSDK_NGX_FAILED(NVSDK_NGX_Parameter_GetUI(params, keys[i], &preset)) ||
            preset != NVSDK_NGX_DLSS_Hint_Render_Preset_M)
            return NVSDK_NGX_Result_FAIL_InvalidParameter;
    }
    return NGX_VULKAN_CREATE_DLSS_EXT(list, creation, visibility, handle, params, description);
}
#define NGX_VULKAN_CREATE_DLSS_EXT studio_create_sr
