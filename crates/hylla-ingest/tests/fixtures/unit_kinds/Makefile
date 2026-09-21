# Declaration constructs a makefile can carry.
CC := cc
CFLAGS ?= -O2 -Wall
SOURCES = sample.c
OBJECTS := $(SOURCES:.c=.o)
export PREFIX = /usr/local

.PHONY: all clean install

all: sample

sample: $(OBJECTS)
	$(CC) $(CFLAGS) -o $@ $(OBJECTS)

%.o: %.c
	$(CC) $(CFLAGS) -c -o $@ $<

install: sample
	install -m 0755 sample $(PREFIX)/bin/sample

clean:
	rm -f sample $(OBJECTS)

ifeq ($(DEBUG),1)
CFLAGS += -g
endif

define announce
	@echo "building $(1)"
endef

STAMP := $(shell date +%s)
FOUND := $(wildcard *.c)
UPPER = $(call announce,sample)

include config.mk
-include optional.mk

vpath %.c src

.SUFFIXES: .c .o
