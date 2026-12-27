/* The generator refuses this image because debug strings in its data tail do
 * not decode as instructions. They are never executed, so register it here. */
#include "spu_workload.h"
#define IMG(s) spu_defb80bcad27fe066d89b1581b10fe3a4f31b4fb4ea3e2f46469657ede7272c1_##s
extern void spu_begin_image(int image_id);
extern void IMG(spu_func_00003050)(spu_context*);
extern void IMG(spu_recomp_register)(void);
/* The mixer copies this effect plugin (SPU ELF at EBOOT 0x650100) to the heap and then
 * to a free spot in local store, so it is lifted with --reloc and found by its bytes. */
extern void fmod_dsp_spu_recomp_register(void);
extern void spu_overlay_register_sig_reloc(const uint8_t sig[16], uint32_t span, uint32_t canon, int image_id);
static const uint8_t dsp_sig[16] = {
#include <dsp_signature.inc>
};
__attribute__((constructor)) static void register_audio_mixer(void)
{
    spu_begin_image(502249483);
    IMG(spu_recomp_register)();
    spu_workload_register_img(0x39EAE3D827E2D1CDULL, IMG(spu_func_00003050), 502249483, "audio mixer");
    spu_workload_register_img(0xB9A13C3A4C68E0ADULL, IMG(spu_func_00003050), 502249483, "audio mixer.text");
    spu_begin_image(900);
    fmod_dsp_spu_recomp_register();
    spu_overlay_register_sig_reloc(dsp_sig, 0x27C0, 0x80, 900);
    spu_begin_image(0);
}
