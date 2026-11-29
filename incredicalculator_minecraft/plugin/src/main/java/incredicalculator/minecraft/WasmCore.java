package incredicalculator.minecraft;

import com.dylibso.chicory.compiler.MachineFactoryCompiler;
import com.dylibso.chicory.runtime.ExportFunction;
import com.dylibso.chicory.runtime.HostFunction;
import com.dylibso.chicory.runtime.ImportValues;
import com.dylibso.chicory.runtime.Instance;
import com.dylibso.chicory.runtime.Machine;
import com.dylibso.chicory.wasm.Parser;
import com.dylibso.chicory.wasm.WasmModule;
import com.dylibso.chicory.wasm.types.FunctionType;
import com.dylibso.chicory.wasm.types.ValType;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;
import java.util.function.Function;

/**
 * One running calculator: an instance of the Rust core
 * (incredicalculator_minecraft/src/lib.rs) compiled to WebAssembly. Not
 * thread-safe; use it from the server thread.
 */
final class WasmCore {
    /** Bytes per {@code Bar} in the core's frame: 7 four-byte fields. */
    private static final int BAR_BYTES = 28;

    static final int UPDATE_FRAME_CHANGED = 1;
    static final int UPDATE_WANTS_REALTIME = 2;

    /**
     * The parsed module, translated to JVM bytecode once and shared by every
     * calculator.
     */
    record Compiled(WasmModule module, Function<Instance, Machine> machineFactory) {
        static Compiled of(byte[] wasm) {
            WasmModule module = Parser.parse(wasm);
            return new Compiled(module, MachineFactoryCompiler.compile(module));
        }
    }

    /** A straight bar, in canvas pixels; see {@code Bar} in lib.rs. */
    record Bar(float x0, float y0, float x1, float y1, float thickness, int color, int layer) {}

    private final Instance instance;
    private final ExportFunction key;
    private final ExportFunction update;
    private final ExportFunction framePtr;
    private final ExportFunction frameLen;
    private final ExportFunction keyLegend;
    private final ExportFunction keyName;
    private final ExportFunction textPtr;
    private final int keyCount;

    WasmCore(Compiled compiled, Consumer<String> log) {
        HostFunction hostLog = new HostFunction(
                "env",
                "host_log",
                FunctionType.of(List.of(ValType.I32, ValType.I32), List.of()),
                (instance, args) -> {
                    log.accept(instance.memory().readString((int) args[0], (int) args[1]));
                    return null;
                });
        instance = Instance.builder(compiled.module())
                .withImportValues(ImportValues.builder().addFunction(hostLog).build())
                .withMachineFactory(compiled.machineFactory())
                .build();
        key = instance.export("ic_key");
        update = instance.export("ic_update");
        framePtr = instance.export("ic_frame_ptr");
        frameLen = instance.export("ic_frame_len");
        keyLegend = instance.export("ic_key_legend");
        keyName = instance.export("ic_key_name");
        textPtr = instance.export("ic_text_ptr");
        instance.export("ic_init").apply();
        keyCount = (int) instance.export("ic_key_count").apply()[0];
    }

    int keyCount() {
        return keyCount;
    }

    void key(int index, boolean down) {
        key.apply(index, down ? 1 : 0);
    }

    /** Runs the shell once; returns {@code UPDATE_*} flags. */
    int update(long millis) {
        return (int) update.apply(millis)[0];
    }

    List<Bar> frame() {
        int ptr = (int) framePtr.apply()[0];
        int len = (int) frameLen.apply()[0];
        ByteBuffer bytes = ByteBuffer.wrap(instance.memory().readBytes(ptr, len * BAR_BYTES))
                .order(ByteOrder.LITTLE_ENDIAN);
        List<Bar> bars = new ArrayList<>(len);
        for (int i = 0; i < len; i++) {
            bars.add(new Bar(
                    bytes.getFloat(),
                    bytes.getFloat(),
                    bytes.getFloat(),
                    bytes.getFloat(),
                    bytes.getFloat(),
                    bytes.getInt(),
                    bytes.getInt()));
        }
        return bars;
    }

    /** A key's legend: {@code which} 0 alone, 1 with Shift, 2 with Super. */
    String legend(int index, int which) {
        return text(keyLegend.apply(index, which)[0]);
    }

    /** The name scripts use for a key, such as "7" or "shift". */
    String name(int index) {
        return text(keyName.apply(index)[0]);
    }

    private String text(long len) {
        int ptr = (int) textPtr.apply()[0];
        byte[] bytes = instance.memory().readBytes(ptr, (int) len);
        return new String(bytes, StandardCharsets.UTF_8);
    }
}
