RWStructuredBuffer<uint> pixels : register(u0);

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint x = id.x;
    uint y = id.y;
    uint red = (x * 5 + y) & 255;
    uint green = (y * 7 + x) & 255;
    uint blue = (x ^ y) * 3;
    pixels[y * 64 + x] = red | (green << 8) | (blue << 16) | 0xff000000;
}
