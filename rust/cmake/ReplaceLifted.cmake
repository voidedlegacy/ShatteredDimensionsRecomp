# shattered_replace_lifted(<list variable> <function>...)
#
# Makes room for handwritten replacements of recompiled functions. Each file in
# the list that defines one of them is swapped for a copy in the build directory
# in which the definition is called recomp_<function>. Every caller, direct ones
# in the same file included, and the function table then link to whatever the
# port defines as <function>, and the original stays callable. The recompiler's
# output is never changed.
#
# Call it once per list, with all of that list's functions: a file with several
# of them is then written once, and not at all when nothing changed. The copies
# of each list have their own directory, since two modules' files can share a
# name, and include the header that was beside the original.
#
# The copies are generated code: they stay in the build directory.
function(shattered_replace_lifted list_name)
    set(pending ${ARGN})
    set(out_dir "${CMAKE_BINARY_DIR}/rust-replaced/${list_name}")
    set(result "")
    foreach(source IN LISTS ${list_name})
        set(found "")
        if(pending)
            file(READ "${source}" text)
            foreach(function IN LISTS pending)
                set(definition "\nvoid ${function}(ppu_context* ctx) {")
                string(FIND "${text}" "${definition}" at)
                if(NOT at EQUAL -1)
                    string(REPLACE "${definition}"
                        "\nextern \"C\" void recomp_${function}(ppu_context* ctx) {" text "${text}")
                    list(APPEND found "${function}")
                endif()
            endforeach()
        endif()
        if(NOT found)
            list(APPEND result "${source}")
            continue()
        endif()
        list(REMOVE_ITEM pending ${found})
        get_filename_component(name "${source}" NAME)
        get_filename_component(directory "${source}" DIRECTORY)
        string(REPLACE "#include \"ppu_recomp.h\"" "#include \"${directory}/ppu_recomp.h\"" text "${text}")
        set(copy "${out_dir}/${name}")
        # Only touched when it changes: these files take minutes to compile.
        file(WRITE "${copy}.new" "${text}")
        configure_file("${copy}.new" "${copy}" COPYONLY)
        list(APPEND result "${copy}")
        set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${source}")
        string(REPLACE ";" " " found "${found}")
        message(STATUS "Rust replaces:   ${found} (${name})")
    endforeach()
    if(pending)
        message(FATAL_ERROR "${pending}: not in the recompiled sources (${list_name}), so the Rust replacement cannot be linked in.")
    endif()
    set(${list_name} "${result}" PARENT_SCOPE)
endfunction()
