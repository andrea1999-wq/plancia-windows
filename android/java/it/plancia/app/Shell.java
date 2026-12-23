package it.plancia.app;

/** Un terminale aperto. */
interface Shell { void write(String s); void resize(int cols, int rows); void close(); }
