// The Host's work on a screen picture that stays on the graphics chip
// (see chip.rs). All sums are whole numbers, the same as in yuv.rs.

cbuffer Numbers : register(b0) {
    int2 at;      // where the drawn box starts in the picture
    int2 size;    // the picture's size
    uint columns; // squares in a row
    uint3 unused;
};

Texture2D<float4> first : register(t0);
Texture2D<float4> second : register(t1);
Texture2D<float4> third : register(t2);
RWStructuredBuffer<uint> flags : register(u0);

// One triangle that covers the whole target.
float4 everything(uint id : SV_VertexID) : SV_Position {
    float2 uv = float2((id << 1) & 2, id & 2);
    return float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
}

// The screen (first) with the mouse pointer over it, known from how it looks
// on black (second) and on white (third): that covers see-through pointers and
// those that turn the colours under them round.
float4 pointer(float4 pos : SV_Position) : SV_Target {
    int2 p = int2(pos.xy);
    float3 under = first.Load(int3(p, 0)).rgb;
    float3 black = second.Load(int3(p - at, 0)).rgb;
    float3 white = third.Load(int3(p - at, 0)).rgb;
    return float4(saturate(black + under * (white - black)), 1);
}

int3 colour(int2 p) {
    return int3(first.Load(int3(min(p, size - 1), 0)).rgb * 255.0 + 0.5);
}

float luma(float4 pos : SV_Position) : SV_Target {
    int3 c = colour(int2(pos.xy));
    return clamp((54 * c.r + 183 * c.g + 19 * c.b + 128) >> 8, 0, 255) / 255.0;
}

float2 chroma(float4 pos : SV_Position) : SV_Target {
    int2 p = int2(pos.xy) * 2;
    int3 c = colour(p) + colour(p + int2(1, 0)) + colour(p + int2(0, 1)) + colour(p + int2(1, 1));
    int u = (-29 * c.r - 99 * c.g + 128 * c.b + 512) >> 10;
    int v = (128 * c.r - 116 * c.g - 12 * c.b + 512) >> 10;
    return clamp(int2(u, v) + 128, 0, 255) / 255.0;
}

// Marks every 64 x 64 square in which two pictures differ.
[numthreads(8, 8, 1)]
void compare(uint3 id : SV_DispatchThreadID) {
    if (id.x >= (uint)size.x || id.y >= (uint)size.y) {
        return;
    }
    if (any(first.Load(int3(id.xy, 0)).rgb != second.Load(int3(id.xy, 0)).rgb)) {
        flags[(id.y / 64) * columns + id.x / 64] = 1;
    }
}
