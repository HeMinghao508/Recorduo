// Local bridge for C bitfields, versioned unions and GUIDs in nvEncodeAPI.h.
// The encoder links against the system driver dynamically. No import library.
#include <windows.h>
#include <stdint.h>
#include "nvEncodeAPI.h"
typedef struct {
    NV_ENCODE_API_FUNCTION_LIST api;
    void *encoder;
    HMODULE library;
    uint32_t w,h;
} Encoder;
typedef struct {
    NV_ENC_REGISTERED_PTR registered;
    NV_ENC_INPUT_PTR mapped;
    NV_ENC_OUTPUT_PTR output;
} Slot;
#define TRY(call) do { NVENCSTATUS status=(call); if(status!=NV_ENC_SUCCESS)return (int)status; } while(0)

int nv_open(Encoder **handle,void *device,uint32_t width,uint32_t height,uint32_t fps,uint8_t cq,uint32_t *gop,uint32_t *step,uint32_t *look){
    Encoder *e=(Encoder*)calloc(1,sizeof(*e));
    if(!e)return -1;
    *handle=e;
    e->library=LoadLibraryExW(L"nvEncodeAPI64.dll",NULL,LOAD_LIBRARY_SEARCH_SYSTEM32);
    if(!e->library)return -2;
    typedef NVENCSTATUS (NVENCAPI *create)(NV_ENCODE_API_FUNCTION_LIST*);
    create init=(create)(void*)GetProcAddress(e->library,"NvEncodeAPICreateInstance");
    if(!init)return -3;
    e->w=width;e->h=height;
    e->api.version=NV_ENCODE_API_FUNCTION_LIST_VER;
    TRY(init(&e->api));
    NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS session={0};
    session.version=NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER;
    session.apiVersion=NVENCAPI_VERSION;
    session.deviceType=NV_ENC_DEVICE_TYPE_DIRECTX;
    session.device=device;
    TRY(e->api.nvEncOpenEncodeSessionEx(&session,&e->encoder));
    NV_ENC_INITIALIZE_PARAMS p={0};
    p.version=NV_ENC_INITIALIZE_PARAMS_VER;
    p.encodeGUID=NV_ENC_CODEC_H264_GUID;
    p.presetGUID=NV_ENC_PRESET_P4_GUID;
    p.tuningInfo=NV_ENC_TUNING_INFO_HIGH_QUALITY;
    p.frameRateNum=fps;p.frameRateDen=1;
    p.encodeWidth=p.darWidth=width;
    p.encodeHeight=p.darHeight=height;
    p.enablePTD=1;
    NV_ENC_PRESET_CONFIG preset={0};
    preset.version=NV_ENC_PRESET_CONFIG_VER;
    preset.presetCfg.version=NV_ENC_CONFIG_VER;
    TRY(e->api.nvEncGetEncodePresetConfigEx(e->encoder,p.encodeGUID,p.presetGUID,p.tuningInfo,&preset));
    p.encodeConfig=&preset.presetCfg;
    NV_ENC_CONFIG *cfg=p.encodeConfig;
    cfg->profileGUID=NV_ENC_H264_PROFILE_HIGH_GUID;
    cfg->rcParams.rateControlMode=NV_ENC_PARAMS_RC_VBR;
    cfg->rcParams.averageBitRate=0;
    cfg->rcParams.maxBitRate=0;
    cfg->rcParams.targetQuality=cq;
    cfg->rcParams.targetQualityLSB=0;
    cfg->rcParams.multiPass=NV_ENC_MULTI_PASS_DISABLED;
    NV_ENC_CONFIG_H264 *h=&cfg->encodeCodecConfig.h264Config;
    h->chromaFormatIDC=1;
    h->idrPeriod=cfg->gopLength;
    h->repeatSPSPPS=1;
    NV_ENC_CONFIG_H264_VUI_PARAMETERS *v=&h->h264VUIParameters;
    v->videoSignalTypePresentFlag=1;v->videoFormat=NV_ENC_VUI_VIDEO_FORMAT_UNSPECIFIED;
    v->videoFullRangeFlag=0;v->colourDescriptionPresentFlag=1;
    v->colourPrimaries=NV_ENC_VUI_COLOR_PRIMARIES_BT709;
    v->transferCharacteristics=NV_ENC_VUI_TRANSFER_CHARACTERISTIC_BT709;
    v->colourMatrix=NV_ENC_VUI_MATRIX_COEFFS_BT709;
    *gop=cfg->gopLength;*step=cfg->frameIntervalP;
    *look=cfg->rcParams.enableLookahead?cfg->rcParams.lookaheadDepth:0;
    TRY(e->api.nvEncInitializeEncoder(e->encoder,&p));
    return 0;
}

int nv_register(Encoder *e,Slot *s,void *image){
    NV_ENC_REGISTER_RESOURCE resource={0};
    resource.version=NV_ENC_REGISTER_RESOURCE_VER;
    resource.resourceType=NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX;
    resource.resourceToRegister=image;
    resource.width=e->w;resource.height=e->h;
    resource.bufferFormat=NV_ENC_BUFFER_FORMAT_NV12;
    resource.bufferUsage=NV_ENC_INPUT_IMAGE;
    TRY(e->api.nvEncRegisterResource(e->encoder,&resource));
    s->registered=resource.registeredResource;
    NV_ENC_CREATE_BITSTREAM_BUFFER stream={0};
    stream.version=NV_ENC_CREATE_BITSTREAM_BUFFER_VER;
    TRY(e->api.nvEncCreateBitstreamBuffer(e->encoder,&stream));
    s->output=stream.bitstreamBuffer;
    return 0;
}
int nv_submit(Encoder *e,Slot *s,uint32_t index){
    NV_ENC_MAP_INPUT_RESOURCE map={0};
    map.version=NV_ENC_MAP_INPUT_RESOURCE_VER;
    map.registeredResource=s->registered;
    TRY(e->api.nvEncMapInputResource(e->encoder,&map));
    s->mapped=map.mappedResource;
    NV_ENC_PIC_PARAMS p={0};
    p.version=NV_ENC_PIC_PARAMS_VER;
    p.inputBuffer=s->mapped;
    p.bufferFmt=map.mappedBufferFmt;
    p.inputWidth=e->w;p.inputHeight=e->h;
    p.inputTimeStamp=p.frameIdx=index;
    p.inputDuration=1;
    p.outputBitstream=s->output;
    p.pictureStruct=NV_ENC_PIC_STRUCT_FRAME;
    NVENCSTATUS status=e->api.nvEncEncodePicture(e->encoder,&p);
    return status==NV_ENC_ERR_NEED_MORE_INPUT?-100:(int)status;
}
int nv_drain(Encoder *e){
    NV_ENC_PIC_PARAMS p={0};
    p.version=NV_ENC_PIC_PARAMS_VER;
    p.encodePicFlags=NV_ENC_PIC_FLAG_EOS;
    return (int)e->api.nvEncEncodePicture(e->encoder,&p);
}
int nv_read(Encoder *e,Slot *s,uint8_t **data,uint32_t *size,uint64_t *pts){
    NV_ENC_LOCK_BITSTREAM lock={0};
    lock.version=NV_ENC_LOCK_BITSTREAM_VER;
    lock.outputBitstream=s->output;
    TRY(e->api.nvEncLockBitstream(e->encoder,&lock));
    *data=(uint8_t*)lock.bitstreamBufferPtr;
    *size=lock.bitstreamSizeInBytes;
    *pts=lock.outputTimeStamp;
    return 0;
}
int nv_release(Encoder *e,Slot *s){
    TRY(e->api.nvEncUnlockBitstream(e->encoder,s->output));
    TRY(e->api.nvEncUnmapInputResource(e->encoder,s->mapped));
    s->mapped=NULL;
    return 0;
}
void nv_unregister(Encoder *e,Slot *s){
    if(s->mapped)e->api.nvEncUnmapInputResource(e->encoder,s->mapped);
    if(s->output)e->api.nvEncDestroyBitstreamBuffer(e->encoder,s->output);
    if(s->registered)e->api.nvEncUnregisterResource(e->encoder,s->registered);
}
void nv_close(Encoder *e){
    if(!e)return;
    if(e->encoder)e->api.nvEncDestroyEncoder(e->encoder);
    if(e->library)FreeLibrary(e->library);
    free(e);
}
