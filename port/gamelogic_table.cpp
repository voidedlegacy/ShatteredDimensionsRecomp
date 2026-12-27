/* Built against the module's own header, unlike the rest of the port. */
#include "recompiled_gamelogic2/ppu_recomp.h"
#include <cstdio>
#include <cstdlib>
extern "C" uint8_t* vm_base;
extern "C" void ppu_register_function(uint64_t addr, void (*fn)(ppu_context*));

/* Last Hobgoblin fight, class Goblin060ParkingControl: its message handler (self, message, data).
 * After a death the fight waits in state 0 for its start message (0x10ADF418), which brings Hobgoblin on. If
 * Spider-Man fell, he left the roof, and being put back on it also sends "entered the roof" (0x848495D5
 * {roof area, clip}). For the first visit that message starts the fight as well. When it comes first, the fight is
 * started twice within a frame or two; the second start undoes Hobgoblin's entrance, and he stays away for good. A level
 * loaded afresh gets the two the other way round, and ignores the area. So here too: no area before the start. */
extern "C" void port_goblin_parking(ppu_context* c)
{
    const uint32_t self = (uint32_t)c->gpr[3], data = (uint32_t)c->gpr[5], area = self + 0x68;
    if ((uint32_t)c->gpr[4] != 0x848495D5u || !data || vm_read32(self + 0x14) != 0 || vm_read32(data + 4) != vm_read32(area)) { gl_func_302F1658(c); return; }
    fprintf(stderr, "[port] Hobgoblin: roof entered before the fight was started; ignored\n");
    const uint32_t keep = vm_read32(area);
    vm_write32(area, 0xFFFFFFFFu);      /* the rest of the handler still sees the message */
    gl_func_302F1658(c);
    vm_write32(area, keep);
}

void port_register_gamelogic()
{
    for (uint64_t i = 0; i < gl_function_table_count; i++)
        if (gl_function_table[i].func) ppu_register_function(gl_function_table[i].addr, gl_function_table[i].func);
    if (!getenv("PORT_NO_ROOF_WAIT")) ppu_register_function(0x302F1658u, port_goblin_parking);
    fprintf(stderr, "[port] GameLogic: %llu functions registered\n", (unsigned long long)gl_function_table_count);
}
